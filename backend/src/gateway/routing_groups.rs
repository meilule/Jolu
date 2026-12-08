//! 路由分组（`group/<slug>`）：把多个「来源/模型」成员组成一个可选的模型 id，
//! 按策略在成员间分摊与转移（对齐 magpie 的 routing group 语义）。
//!
//! - 六种策略：`order`（依次到不能答）、`rotate`（逐请求轮转）、`usage`（最少先用）、
//!   `smart`（配额剩余先到先用）、`pace`（按周期剩余配速）、`intent`（小模型判每轮意图，
//!   强档 / 轻档成员分流，见 `intent.rs`；默认不启用，要用户专门建这种分组）。smart / pace 依赖各账号的
//!   额度窗口快照，快照不可用时**降级为 order**并在路由 trace 里说明，不静默假装。
//! - 成员支持嵌套分组（成员 slug 以 `group/` 开头时递归展开，深度有上限防环）。
//! - 会话亲和与冷却在 wire 层的候选循环里生效，这里只产出**有序候选**。

use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;
use std::sync::Mutex;

/// 轮转游标（rotate 策略）：按分组 slug 记忆，进程内即可——重启归零无害，
/// 只影响「从哪个成员开始」，不影响成员顺序本身。
static ROTATE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, u64>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// 取轮转游标。锁被毒化时按空表处理（丢一轮游标，无害）。
pub(crate) fn rotate_state() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, u64>> {
    ROTATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 嵌套展开上限：环（A 包含 B、B 包含 A）到此为止，不再深入。
const MAX_EXPAND_DEPTH: usize = 4;
/// 保存时允许的嵌套深度（magpie R2 同值）；超过或成环的分组直接拒存。
const MAX_SAVE_DEPTH: usize = 8;

#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct RoutingGroup {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub strategy: String,
    pub members: Vec<GroupMember>,
    pub created_ms: i64,
    /// 「按意图」策略的判定配置；其他策略不看它。旧数据没有这一列按 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<IntentConfig>,
    /// 是否在对外模型目录（Agent 菜单与 `/v1/models`）中收起本组合包含的单模型。
    #[serde(default)]
    pub hide_members: bool,
}

/// 意图判定配置（`intent` 策略）。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct IntentConfig {
    /// 判意图用的模型 id（`<来源>/<模型>`，不能是分组）。
    pub classifier: String,
    /// 判定超时（毫秒）；None 按默认值。超时按强档走。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct GroupMember {
    /// 来源 slug；嵌套分组时为 `group/<组slug>`。
    pub slug: String,
    pub model: String,
    /// 临时暂停到这个时刻（毫秒）；None = 未暂停。旧数据缺这个字段按未暂停处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_until_ms: Option<i64>,
    /// 「轮转」时的权重（每轮出现几次）；None / 0 按 1。其他策略不看它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u32>,
    /// 「按意图」时的档位：`light` = 快问题用的便宜模型；其余（含缺省）= 强档。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
}

/// 成员失败后的休置时长：可转移错误（429 / 5xx 等）之后这个成员排到候选末尾一会儿，
/// 别让下一个请求又先撞上它（magpie 成员 rest 的近似；账号级冷却另由 429 的 Retry-After 管）。
const MEMBER_REST_MS: i64 = 60_000;

static RESTED: std::sync::LazyLock<Mutex<HashMap<String, i64>>> = std::sync::LazyLock::new(Default::default);

fn rest_key(group: &str, member: &GroupMember) -> String {
    format!("{group}\0{}\0{}", member.slug, member.model)
}

/// 记一次成员失败：`group` 是分组 slug。
pub(crate) fn rest_member(group: &str, slug: &str, model: &str, now_ms: i64) {
    let key = format!("{group}\0{slug}\0{model}");
    if let Ok(mut map) = RESTED.lock() {
        map.retain(|_, until| *until > now_ms);
        map.insert(key, now_ms + MEMBER_REST_MS);
    }
}

/// 成员此刻是否处于休置中（刚失败过，暂时排到候选末尾）。
///
/// 公开给测试用：失败转移之后要能断言「失败的成员确实被休置」，
/// 否则「下一个请求会不会又先撞上它」只能靠再发一次请求间接验证。
pub(crate) fn is_rested(group: &str, member: &GroupMember, now_ms: i64) -> bool {
    RESTED.lock().map(|map| map.get(&rest_key(group, member)).is_some_and(|until| *until > now_ms)).unwrap_or(false)
}

impl GroupMember {
    /// 是否在 `now` 处于暂停中（已到期视为恢复）。
    pub(crate) fn is_paused(&self, now: i64) -> bool {
        self.paused_until_ms.is_some_and(|until| until > now)
    }

    /// 是否轻档成员（`intent` 策略）；缺省或其他值都算强档。
    pub(crate) fn is_light(&self) -> bool {
        self.tier.as_deref() == Some("light")
    }
}

/// 「按意图」：判定档位的成员排到前面，另一档留在后面兜底（stable，档内顺序与会话亲和不变）。
/// 判定为强档时轻档成员仍是兜底——强档都失败时用便宜模型答总比报错好。
pub(crate) fn prefer_tier(members: &mut [GroupMember], light: bool) {
    members.sort_by_key(|m| m.is_light() != light);
}

pub(crate) fn normalize_strategy(strategy: &str) -> &'static str {
    match strategy.trim() {
        "rotate" => "rotate",
        "usage" => "usage",
        "smart" => "smart",
        "pace" => "pace",
        "intent" => "intent",
        _ => "order",
    }
}

type GroupRow = (String, String, String, String, String, i64, Option<String>, i64);

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<GroupRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get::<_, Option<i64>>(7).ok().flatten().unwrap_or(0),
    ))
}

fn row_to_group((id, slug, name, strategy, members_json, created_ms, intent_json, hide_members): GroupRow) -> Result<RoutingGroup, String> {
    let members: Vec<GroupMember> = serde_json::from_str(&members_json)
        .map_err(|error| format!("分组「{name}」的成员配置无效：{error}"))?;
    // 意图配置坏了不拖垮分组：按没配置处理，选路时会如实说明并按强档走
    let intent = intent_json.as_deref().and_then(|text| serde_json::from_str::<IntentConfig>(text).ok());
    Ok(RoutingGroup { id, slug, name, strategy, members, created_ms, intent, hide_members: hide_members != 0 })
}

/// 「按意图」策略的保存前检查：判定模型必须是普通模型 id，且两档都至少有一个成员。
fn validate_intent(strategy: &str, members: &[GroupMember], intent: Option<&IntentConfig>) -> Result<(), String> {
    if strategy != "intent" {
        return Ok(());
    }
    let Some(intent) = intent else {
        return Err("「按意图」分组需要指定判意图用的模型".into());
    };
    let classifier = intent.classifier.trim();
    if classifier.starts_with("group/") {
        return Err("判意图用的模型不能是路由分组（会自己调自己）".into());
    }
    if crate::gateway::route::split_model_id(classifier).is_none() {
        return Err("判意图用的模型要写成「来源/模型」".into());
    }
    if let Some(ms) = intent.timeout_ms {
        if !(crate::gateway::intent::MIN_TIMEOUT_MS..=crate::gateway::intent::MAX_TIMEOUT_MS).contains(&ms) {
            return Err(format!(
                "判定超时要在 {}–{} 毫秒之间",
                crate::gateway::intent::MIN_TIMEOUT_MS,
                crate::gateway::intent::MAX_TIMEOUT_MS
            ));
        }
    }
    if !members.iter().any(GroupMember::is_light) || members.iter().all(GroupMember::is_light) {
        return Err("「按意图」分组的强档和轻档都至少要有一个成员".into());
    }
    Ok(())
}

pub(crate) fn list(conn: &Connection) -> rusqlite::Result<Vec<RoutingGroup>> {
    let mut stmt = conn.prepare(
        "SELECT id, slug, name, strategy, members_json, created_ms, intent_json, COALESCE(hide_members, 0) FROM routing_groups ORDER BY created_ms ASC",
    )?;
    let rows = stmt.query_map([], read_row)?;
    let mut out = Vec::new();
    for row in rows {
        match row_to_group(row?) {
            Ok(group) => out.push(group),
            // 单个分组的成员配置坏了不拖垮整个列表；管理界面能看到名字并修复它
            Err(error) => eprintln!("[路由分组] {error}"),
        }
    }
    Ok(out)
}

pub(crate) fn get(conn: &Connection, slug: &str) -> Result<Option<RoutingGroup>, String> {
    conn.query_row(
        "SELECT id, slug, name, strategy, members_json, created_ms, intent_json, COALESCE(hide_members, 0) FROM routing_groups WHERE slug = ?1",
        [slug],
        read_row,
    )
    .optional()
    .map_err(|error| error.to_string())?
    .map(row_to_group)
    .transpose()
}

fn validate_members(members: &[GroupMember]) -> Result<(), String> {
    if members.is_empty() {
        return Err("分组至少要有一个成员".into());
    }
    for member in members {
        if member.slug.trim().is_empty() || member.model.trim().is_empty() {
            return Err("成员的来源与模型都不能为空".into());
        }
    }
    Ok(())
}

/// 成员去重（同一「来源/模型」只留第一次出现的那个，保留它的暂停设置）。
/// 为什么：重复成员在顺序 / 轮转里会被算两次，「轮转」也就不再均匀（magpie R1）。
pub(crate) fn dedupe_members(members: &[GroupMember]) -> Vec<GroupMember> {
    let mut seen = std::collections::HashSet::new();
    members
        .iter()
        .filter(|m| seen.insert((m.slug.trim().to_string(), m.model.trim().to_string())))
        .cloned()
        .collect()
}

/// 保存前检查嵌套：引用的分组要存在，展开不能回到自己（成环），深度不超过 [`MAX_SAVE_DEPTH`]。
/// `lookup` 按 slug 取别的分组的成员（保存中的这个分组用新成员）。
pub(crate) fn check_nesting(
    slug: &str,
    members: &[GroupMember],
    lookup: &dyn Fn(&str) -> Option<Vec<GroupMember>>,
) -> Result<(), String> {
    fn visit(
        current: &str,
        members: &[GroupMember],
        path: &mut Vec<String>,
        lookup: &dyn Fn(&str) -> Option<Vec<GroupMember>>,
    ) -> Result<(), String> {
        if path.len() > MAX_SAVE_DEPTH {
            return Err(format!("分组嵌套超过 {MAX_SAVE_DEPTH} 层：{}", path.join(" → ")));
        }
        for member in members {
            let Some(child) = member.slug.strip_prefix("group/").or_else(|| (member.slug == "group").then_some(member.model.as_str())) else { continue };
            if path.iter().any(|seen| seen == child) {
                return Err(format!("分组嵌套成环：{} → {child}", path.join(" → ")));
            }
            let Some(grandchildren) = lookup(child) else {
                return Err(format!("成员引用的分组「{child}」不存在"));
            };
            path.push(child.to_string());
            visit(child, &grandchildren, path, lookup)?;
            path.pop();
        }
        let _ = current;
        Ok(())
    }
    visit(slug, members, &mut vec![slug.to_string()], lookup)
}

/// 从数据库读别的分组的成员（`check_nesting` 用）。
fn lookup_in(conn: &Connection) -> impl Fn(&str) -> Option<Vec<GroupMember>> + '_ {
    move |slug: &str| get(conn, slug).ok().flatten().map(|group| group.members)
}

pub(crate) fn create(
    conn: &Connection,
    slug: &str,
    name: &str,
    strategy: &str,
    members: &[GroupMember],
    intent: Option<&IntentConfig>,
) -> Result<RoutingGroup, String> {
    validate_members(members)?;
    let members = &dedupe_members(members)[..];
    let slug = slug.trim();
    if slug.is_empty() || !slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err("分组 id 只能用小写字母、数字和连字符".into());
    }
    check_nesting(slug, members, &lookup_in(conn))?;
    let strategy = normalize_strategy(strategy);
    validate_intent(strategy, members, intent)?;
    // id 带上 slug：只用毫秒时间戳时，同一毫秒建两个分组会主键冲突、被误报成「id 已被占用」
    let id = format!("rg-{}-{slug}", chrono::Utc::now().timestamp_millis());
    let members_json = serde_json::to_string(members).map_err(|error| format!("成员序列化失败：{error}"))?;
    let intent_json = intent.map(serde_json::to_string).transpose().map_err(|error| format!("意图配置序列化失败：{error}"))?;
    conn.execute(
        "INSERT INTO routing_groups(id, slug, name, strategy, members_json, created_ms, intent_json) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        rusqlite::params![id, slug, name.trim(), strategy, members_json, chrono::Utc::now().timestamp_millis(), intent_json],
    )
    .map_err(|error| if error.to_string().contains("UNIQUE") { format!("分组 id「{slug}」已被占用") } else { error.to_string() })?;
    crate::gateway::runtime_state::invalidate_global();
    get(conn, slug)?.ok_or_else(|| "分组创建后读取失败".into())
}

/// 更新分组：名称 / 策略 / 成员 / 意图配置都可选，缺省的保持原值。
/// 合并后的结果按「按意图」规则再检查一次（例如只改策略为 intent 时也要有判定模型与两档成员）。
pub(crate) fn update(
    conn: &Connection,
    slug: &str,
    name: Option<&str>,
    strategy: Option<&str>,
    members: Option<&[GroupMember]>,
    intent: Option<&IntentConfig>,
) -> Result<(), String> {
    let deduped = members.map(dedupe_members);
    let members = deduped.as_deref();
    if let Some(members) = members {
        validate_members(members)?;
        check_nesting(slug, members, &lookup_in(conn))?;
    }
    let strategy = strategy.map(normalize_strategy);
    if let Some(current) = get(conn, slug)? {
        let merged_strategy = strategy.unwrap_or(current.strategy.as_str());
        let merged_members = members.unwrap_or(&current.members);
        validate_intent(merged_strategy, merged_members, intent.or(current.intent.as_ref()))?;
    }
    let members_json = match members {
        Some(members) => Some(serde_json::to_string(members).map_err(|error| format!("成员序列化失败：{error}"))?),
        None => None,
    };
    let intent_json = intent.map(serde_json::to_string).transpose().map_err(|error| format!("意图配置序列化失败：{error}"))?;
    conn.execute(
        "UPDATE routing_groups SET name = COALESCE(?2, name), strategy = COALESCE(?3, strategy), members_json = COALESCE(?4, members_json), intent_json = COALESCE(?5, intent_json) WHERE slug = ?1",
        rusqlite::params![slug, name, strategy, members_json, intent_json],
    )
    .map_err(|error| error.to_string())?;
    crate::gateway::runtime_state::invalidate_global();
    Ok(())
}

pub(crate) fn set_hide_members(conn: &Connection, slug: &str, hide: bool) -> Result<(), String> {
    conn.execute(
        "UPDATE routing_groups SET hide_members = ?2 WHERE slug = ?1",
        rusqlite::params![slug, hide as i64],
    )
    .map_err(|error| error.to_string())?;
    crate::gateway::runtime_state::invalidate_global();
    Ok(())
}

pub(crate) fn delete(conn: &Connection, slug: &str) -> Result<(), String> {
    conn.execute("DELETE FROM routing_groups WHERE slug = ?1", [slug]).map_err(|error| error.to_string())?;
    crate::gateway::runtime_state::invalidate_global();
    Ok(())
}

/// 按策略排出成员顺序。
///
/// `rotate_state` 是轮转游标（按分组 slug 记忆，进程内即可，重启归零无害）；
/// `usage_of` 返回成员已用量（来源连接维度，wire 层从流水统计）；`affinity_member`
/// 是该会话已绑定的成员（有则提到最前——prompt cache 值得保留，对齐既有亲和语义）。
/// `now_ms` 用于判定暂停是否到期；`exhausted_of` 表示成员的额度是否已用满
/// （Cap hold：用满的成员降到候选末尾而不是剔除——全员用满时仍要给出候选，
/// 让上游按真实原因报错，而不是网关说「没有可用成员」）。
/// `remaining_of` 返回成员的剩余百分比（`0..=100`）；`pace` 用它排序，
/// 缺值时如实降级为 order 并在 note 里说明——不要拿「重置时间最晚」冒充「剩余最多」。
#[allow(clippy::too_many_arguments)]
pub(crate) fn ordered_members(
    group: &RoutingGroup,
    rotate_state: &mut std::collections::HashMap<String, u64>,
    usage_of: &dyn Fn(&str) -> i64,
    resets_of: &dyn Fn(&str) -> Option<i64>,
    remaining_of: &dyn Fn(&str) -> Option<f64>,
    exhausted_of: &dyn Fn(&str) -> bool,
    now_ms: i64,
    affinity_member: Option<&str>,
) -> (Vec<GroupMember>, Option<String>) {
    let mut note: Option<String> = None;
    // 暂停过滤：到期的自动恢复（不写库，按时间判定即可）
    let paused: Vec<String> = group
        .members
        .iter()
        .filter(|m| m.is_paused(now_ms))
        .map(|m| m.slug.clone())
        .collect();
    let mut members: Vec<GroupMember> = group.members.iter().filter(|m| !m.is_paused(now_ms)).cloned().collect();
    if members.is_empty() && !group.members.is_empty() {
        // 全员暂停：不静默给出空列表，如实说明并把成员原样返回（含暂停中的），
        // 让上游状态决定结果——比网关凭空说「无成员」更可解释
        note = Some(format!("分组成员全部处于暂停中（{}），已忽略暂停继续尝试", paused.join("、")));
        members = group.members.clone();
    } else if !paused.is_empty() {
        note = Some(format!("已跳过暂停中的成员：{}", paused.join("、")));
    }
    match group.strategy.as_str() {
        "rotate" => {
            // 带权轮转：权重 w 的成员每轮出现 w 次（相邻），游标按总权重取模
            let counter = rotate_state.entry(group.slug.clone()).or_insert(0);
            let weights: Vec<u64> = members.iter().map(|m| m.weight.filter(|w| *w > 0).unwrap_or(1) as u64).collect();
            let total: u64 = weights.iter().sum::<u64>().max(1);
            let mut position = *counter % total;
            *counter += 1;
            let mut start = 0;
            for (index, weight) in weights.iter().enumerate() {
                if position < *weight {
                    start = index;
                    break;
                }
                position -= weight;
            }
            members.rotate_left(start);
        }
        "usage" => {
            members.sort_by_key(|m| usage_of(&m.slug));
        }
        "smart" => {
            // 重置最近的先用：额度马上回来的账号先花掉，别浪费在重置等待上（magpie smart）
            let known = members.iter().any(|m| resets_of(&m.slug).is_some());
            if known {
                members.sort_by_key(|m| resets_of(&m.slug).unwrap_or(i64::MAX));
            } else {
                note = Some("策略「smart」需要额度快照（先刷新一次额度），已按 order 执行".into());
            }
        }
        "pace" => {
            // 剩余最多的先用。按**真实剩余百分比**排序（额度快照的 `remaining_percent`），
            // 不按重置时间近似：A 刚重置但已烧掉 90%、B 两天前重置但只用 30% 时，
            // 重置时间会把 A 排前面，而真正宽裕的是 B。
            //
            // ## 为什么「部分成员有数据」时不做半截排序
            //
            // 只剩一两个成员有新鲜快照时（主窗口不在供应商页，只有灵动岛那一条在轮询），
            // 按数据排等于「刚被前端查过的永远第一」，其余成员按配置顺序跟在后面——
            // 决定顺序的是「谁刚被查过」而不是剩余量，比 order 更差。
            //
            // 所以只有**全员**都有新鲜剩余量才按剩余量排；否则整体按 order，
            // 并让调用方去后台补查（`wire` 侧的 `on_quota_stale` 回调）。
            let total = members.len();
            let known = members.iter().filter(|m| remaining_of(&m.slug).is_some()).count();
            if known == 0 {
                note = Some(
                    "策略「pace」需要各成员的额度剩余量（额度快照里没有，已按 order 执行并在后台刷新）".into(),
                );
            } else if known < total {
                note = Some(format!(
                    "{total} 个成员中有 {} 个缺少新鲜的额度剩余量，已按 order 执行并在后台刷新",
                    total - known
                ));
            } else {
                // 全员都有数据：降序，剩余多的在前
                members.sort_by(|a, b| {
                    let left = remaining_of(&a.slug).unwrap_or(-1.0);
                    let right = remaining_of(&b.slug).unwrap_or(-1.0);
                    right.partial_cmp(&left).unwrap_or(std::cmp::Ordering::Equal)
                });
            }
        }
        _ => {}
    }
    // 刚失败过的成员（休置中）排到末尾，不剔除
    let rested = members.iter().filter(|m| is_rested(&group.slug, m, now_ms)).count();
    if rested > 0 {
        members.sort_by_key(|m| is_rested(&group.slug, m, now_ms));
        let text = format!("{rested} 个成员刚失败过，休置中，已排到候选末尾");
        note = Some(match note {
            Some(existing) => format!("{existing}；{text}"),
            None => text,
        });
    }
    // Cap hold：额度用满的成员降到末尾（stable sort 保序），不剔除
    let exhausted_count = members.iter().filter(|m| exhausted_of(&m.slug)).count();
    if exhausted_count > 0 {
        members.sort_by_key(|m| exhausted_of(&m.slug));
        let note_text = format!("{exhausted_count} 个成员额度已用满，已排到候选末尾");
        note = Some(match note {
            Some(existing) => format!("{existing}；{note_text}"),
            None => note_text,
        });
    }
    // 会话亲和：已绑定的成员提到最前（保 prompt cache）。「顺序」策略除外——用户要的是
    // 「第一个能用就用第一个」：第一个休息时会话落到第二个，第一个恢复后要还给它，
    // 不能因为绑定一直粘在第二个上（magpie `82ca554`）。
    if let Some(bound) = affinity_member.filter(|_| group.strategy != "order") {
        if let Some(index) = members.iter().position(|m| m.slug == bound) {
            let member = members.remove(index);
            members.insert(0, member);
        }
    }
    (members, note)
}

/// 展开成员（含嵌套分组）为候选列表；来源在池里不存在的成员跳过并记原因。
/// `source_slug_of` 由调用方提供（嵌套成员需要再查子分组的成员，一层层往下走）。
pub(crate) fn expand(
    members: &[GroupMember],
    depth: usize,
    expand_group: &dyn Fn(&str) -> Option<Vec<GroupMember>>,
) -> (Vec<GroupMember>, Vec<String>) {
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    fn walk(
        members: &[GroupMember],
        depth: usize,
        max: usize,
        out: &mut Vec<GroupMember>,
        skipped: &mut Vec<String>,
        expand_group: &dyn Fn(&str) -> Option<Vec<GroupMember>>,
    ) {
        if depth > max {
            skipped.push("嵌套过深".into());
            return;
        }
        for member in members {
            if let Some(child_slug) = member.slug.strip_prefix("group/") {
                match expand_group(child_slug) {
                    Some(children) => walk(&children, depth + 1, max, out, skipped, expand_group),
                    None => skipped.push(format!("group/{child_slug} 不存在")),
                }
            } else {
                out.push(member.clone());
            }
        }
    }
    walk(members, depth, MAX_EXPAND_DEPTH, &mut out, &mut skipped, expand_group);
    // 嵌套展开后同一「来源/模型」只试一次
    let out = dedupe_members(&out);
    (out, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(slug: &str, model: &str) -> GroupMember {
        GroupMember { slug: slug.into(), model: model.into(), paused_until_ms: None, weight: None, tier: None }
    }

    #[test]
    fn weighted_rotation_gives_each_member_its_share_of_turns() {
        let mut heavy = member("a", "m1");
        heavy.weight = Some(3);
        let group = RoutingGroup { id: "g".into(), slug: "weighted".into(), name: "带权".into(), strategy: "rotate".into(), members: vec![heavy, member("b", "m2")], created_ms: 0, intent: None, hide_members: false };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0;
        let firsts: Vec<String> = (0..8)
            .map(|_| ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 0, None).0[0].slug.clone())
            .collect();
        assert_eq!(firsts, ["a", "a", "a", "b", "a", "a", "a", "b"], "a 每轮 3 次、b 1 次");
    }

    #[test]
    fn a_member_that_just_failed_rests_at_the_back_then_returns() {
        let group = RoutingGroup { id: "g".into(), slug: "rest-test".into(), name: "休置".into(), strategy: "order".into(), members: vec![member("a", "m1"), member("b", "m2")], created_ms: 0, intent: None, hide_members: false };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0;
        rest_member("rest-test", "a", "m1", 1_000);
        let (ordered, note) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 1_500, None);
        assert_eq!(ordered[0].slug, "b");
        assert!(note.unwrap().contains("休置"));
        let (ordered, _) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 1_000 + MEMBER_REST_MS + 1, None);
        assert_eq!(ordered[0].slug, "a", "休置到期回到原位");
    }

    fn no_resets(_: &str) -> Option<i64> {
        None
    }

    /// 没有额度剩余量的成员：`pace` 应当如实降级为 order，而不是拿重置时间冒充。
    fn no_remaining(_: &str) -> Option<f64> {
        None
    }

    fn no_exhausted(_: &str) -> bool {
        false
    }

    fn memory_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS routing_groups (
                id TEXT PRIMARY KEY, slug TEXT UNIQUE NOT NULL, name TEXT NOT NULL,
                strategy TEXT NOT NULL DEFAULT 'order', members_json TEXT NOT NULL DEFAULT '[]',
                created_ms INTEGER NOT NULL, intent_json TEXT, hide_members INTEGER NOT NULL DEFAULT 0);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn intent_groups_need_a_classifier_and_both_tiers() {
        let conn = memory_db();
        let light = |slug: &str| GroupMember { tier: Some("light".into()), ..member(slug, "small") };
        let config = |classifier: &str| IntentConfig { classifier: classifier.into(), timeout_ms: None };
        let both = [member("a", "big"), light("b")];
        let error = create(&conn, "i1", "意图", "intent", &both, None).unwrap_err();
        assert!(error.contains("判意图"), "{error}");
        let error = create(&conn, "i1", "意图", "intent", &both, Some(&config("group/other"))).unwrap_err();
        assert!(error.contains("不能是路由分组"), "{error}");
        let error = create(&conn, "i1", "意图", "intent", &both, Some(&config("bare-model"))).unwrap_err();
        assert!(error.contains("来源/模型"), "{error}");
        let error = create(&conn, "i1", "意图", "intent", &[member("a", "big")], Some(&config("j/m"))).unwrap_err();
        assert!(error.contains("强档和轻档"), "{error}");
        let slow = IntentConfig { classifier: "j/m".into(), timeout_ms: Some(60_000) };
        assert!(create(&conn, "i1", "意图", "intent", &both, Some(&slow)).unwrap_err().contains("毫秒"));
        let group = create(&conn, "i1", "意图", "intent", &both, Some(&config("j/m"))).unwrap();
        assert_eq!(group.strategy, "intent");
        assert_eq!(group.intent, Some(config("j/m")));
        assert!(group.members[1].is_light() && !group.members[0].is_light());
        // 更新按合并后的结果检查：去掉轻档成员要拒绝；其他策略不要求意图配置
        assert!(update(&conn, "i1", None, None, Some(&[member("a", "big")]), None).unwrap_err().contains("强档和轻档"));
        create(&conn, "plain", "普通", "order", &[member("a", "big")], None).unwrap();
        assert!(update(&conn, "plain", None, Some("intent"), None, None).unwrap_err().contains("判意图"));
        update(&conn, "plain", None, Some("intent"), Some(&both), Some(&config("j/m"))).unwrap();
        assert_eq!(get(&conn, "plain").unwrap().unwrap().intent, Some(config("j/m")));
    }

    #[test]
    fn prefer_tier_keeps_order_within_each_tier() {
        let light = |slug: &str| GroupMember { tier: Some("light".into()), ..member(slug, "m") };
        let mut members = vec![member("s1", "m"), light("l1"), member("s2", "m"), light("l2")];
        prefer_tier(&mut members, true);
        let order: Vec<&str> = members.iter().map(|m| m.slug.as_str()).collect();
        assert_eq!(order, ["l1", "l2", "s1", "s2"]);
        prefer_tier(&mut members, false);
        let order: Vec<&str> = members.iter().map(|m| m.slug.as_str()).collect();
        assert_eq!(order, ["s1", "s2", "l1", "l2"]);
    }

    #[test]
    fn create_requires_nonempty_members_and_slug_shape() {
        let conn = memory_db();
        assert!(create(&conn, "daily", "日常", "order", &[], None).is_err(), "空成员要拒绝");
        assert!(create(&conn, "Daily", "日常", "order", &[member("zcode", "glm-5.3")], None).is_err(), "大写 id 要拒绝");
        let group = create(&conn, "daily", "日常", "order", &[member("zcode", "glm-5.3")], None).unwrap();
        assert_eq!(group.strategy, "order");
        assert!(create(&conn, "daily", "重复", "order", &[member("zcode", "glm-5.3")], None).is_err(), "slug 要唯一");
    }

    #[test]
    fn strategy_normalizes_unknown_to_order() {
        assert_eq!(normalize_strategy("rotate"), "rotate");
        assert_eq!(normalize_strategy("what"), "order");
        assert_eq!(normalize_strategy(""), "order");
    }

    #[test]
    fn rotate_walks_members_per_request() {
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily".into(),
            name: "日常".into(),
            strategy: "rotate".into(),
            members: vec![member("a", "m1"), member("b", "m2"), member("c", "m3")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0i64;
        let (first, _) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 0, None);
        assert_eq!(first[0].slug, "a");
        let (second, _) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 0, None);
        assert_eq!(second[0].slug, "b");
        let (third, _) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 0, None);
        assert_eq!(third[0].slug, "c");
        let (fourth, _) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 0, None);
        assert_eq!(fourth[0].slug, "a", "转满一圈回到开头");
    }

    #[test]
    fn duplicate_members_are_kept_once_and_nesting_is_checked_on_save() {
        let members = vec![member("a", "m1"), member("b", "m2"), member("a", "m1")];
        assert_eq!(dedupe_members(&members).len(), 2);
        let groups: std::collections::HashMap<&str, Vec<GroupMember>> = [
            ("inner", vec![member("a", "m1")]),
            ("loop-b", vec![member("group/loop-a", "x")]),
        ]
        .into_iter()
        .collect();
        let lookup = |slug: &str| groups.get(slug).cloned();
        assert!(check_nesting("outer", &[member("group/inner", "x")], &lookup).is_ok());
        let error = check_nesting("loop-a", &[member("group/loop-b", "x")], &lookup).unwrap_err();
        assert!(error.contains("成环") && error.contains("loop-a → loop-b"), "{error}");
        assert!(check_nesting("outer", &[member("group/ghost", "x")], &lookup).unwrap_err().contains("ghost"));
        assert!(check_nesting("self", &[member("group/self", "x")], &lookup).unwrap_err().contains("成环"));
        // 9 层链：超过深度上限
        let chain: std::collections::HashMap<String, Vec<GroupMember>> =
            (1..=9).map(|i| (format!("g{i}"), vec![member(&format!("group/g{}", i + 1), "x")])).chain([("g10".to_string(), vec![member("a", "m")])]).collect();
        let deep = |slug: &str| chain.get(slug).cloned();
        assert!(check_nesting("g0", &[member("group/g1", "x")], &deep).unwrap_err().contains("超过"));
    }

    #[test]
    fn order_gives_the_conversation_back_to_the_first_once_it_is_ready() {
        let mut group = RoutingGroup {
            id: "g".into(),
            slug: "ordered".into(),
            name: "顺序".into(),
            strategy: "order".into(),
            members: vec![member("a", "m1"), member("b", "m2")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0;
        // a 用满时会话落到 b 并绑定 b
        let a_exhausted = |slug: &str| slug == "a";
        let (ordered, _) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &a_exhausted, 0, Some("b"));
        assert_eq!(ordered[0].slug, "b");
        // a 恢复后：即使会话绑定在 b，也回到 a
        let (ordered, _) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 0, Some("b"));
        assert_eq!(ordered[0].slug, "a", "顺序策略不被绑定粘住");
        // 其他策略仍保留绑定
        group.strategy = "rotate".into();
        let (ordered, _) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 0, Some("b"));
        assert_eq!(ordered[0].slug, "b");
    }

    #[test]
    fn usage_orders_least_used_first_and_affinity_wins() {
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily".into(),
            name: "日常".into(),
            strategy: "usage".into(),
            members: vec![member("a", "m1"), member("b", "m2")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let usage = |slug: &str| if slug == "a" { 100 } else { 3 };
        let (ordered, _) = ordered_members(&group, &mut state, &usage, &no_resets, &no_remaining, &no_exhausted, 0, None);
        assert_eq!(ordered[0].slug, "b", "用量最少的排最前");
        // 会话已绑定 b：即使 a 用量更少，亲和也要把 b 提到最前（prompt cache）
        let (ordered, _) = ordered_members(&group, &mut state, &usage, &no_resets, &no_remaining, &no_exhausted, 0, Some("b"));
        assert_eq!(ordered[0].slug, "b");
    }

    #[test]
    fn smart_orders_soonest_reset_first() {
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily".into(),
            name: "日常".into(),
            strategy: "smart".into(),
            members: vec![member("a", "m1"), member("b", "m2")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0i64;
        // a 的额度马上重置：先花 a，别浪费在等待上（magpie smart 语义）
        let resets = |slug: &str| if slug == "a" { Some(1_000) } else { Some(9_000) };
        let (ordered, _) = ordered_members(&group, &mut state, &no_usage, &resets, &no_remaining, &no_exhausted, 0, None);
        assert_eq!(ordered[0].slug, "a");
    }

    /// `pace` 按**真实剩余量**排序，不按重置时间近似。
    ///
    /// 这正是旧实现的错处：a 刚重置（重置时间最早→旧逻辑排最后），但已经烧掉 90%；
    /// b 两天前重置（重置时间最晚→旧逻辑排最前），但只用掉 30%。旧逻辑会先选 b 之后
    /// 才想起 a，而真正宽裕的其实是 b——恰好蒙对；把两者对调就能看出差别。
    #[test]
    fn pace_orders_by_remaining_headroom_not_reset_time() {
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily".into(),
            name: "日常".into(),
            strategy: "pace".into(),
            members: vec![member("a", "m1"), member("b", "m2")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0i64;
        // 重置时间：a 最早（旧逻辑会把它排最后）、b 最晚
        let resets = |slug: &str| if slug == "a" { Some(1_000) } else { Some(9_000) };
        // 真实剩余：a 只剩 10%、b 还有 70%
        let remaining = |slug: &str| if slug == "a" { Some(10.0) } else { Some(70.0) };
        let (ordered, note) = ordered_members(&group, &mut state, &no_usage, &resets, &remaining, &no_exhausted, 0, None);
        assert_eq!(ordered[0].slug, "b", "剩余 70% 的 b 先用");
        assert!(note.is_none(), "全员都有数据时不该有降级说明");
    }

    /// 反向：重置时间最晚的成员剩余量最低时，`pace` 必须把它排到后面。
    ///
    /// 这条锁住「不偷偷退回按重置时间排序」——如果实现被改回旧逻辑，上面的测试会因
    /// 排序键相同而可能通过，这条会失败。
    #[test]
    fn pace_does_not_fall_back_to_reset_order_when_headroom_disagrees() {
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily2".into(),
            name: "日常".into(),
            strategy: "pace".into(),
            members: vec![member("a", "m1"), member("b", "m2")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0i64;
        // b 的重置时间最晚（按旧逻辑排最前），但它只剩 5%
        let resets = |slug: &str| if slug == "a" { Some(1_000) } else { Some(9_000) };
        let remaining = |slug: &str| if slug == "a" { Some(60.0) } else { Some(5.0) };
        let (ordered, _) = ordered_members(&group, &mut state, &no_usage, &resets, &remaining, &no_exhausted, 0, None);
        assert_eq!(ordered[0].slug, "a", "剩余 60% 的 a 先用，即使它重置时间更早");
    }

    /// 部分成员缺剩余量：**整体按 order**，不做半截排序。
    ///
    /// 早先的行为是「有数据的排前面、缺的垫底」。在主窗口不在供应商页时，
    /// 分组里往往只有灵动岛那一条连接有新数据——那时按数据排等于
    /// 「刚被前端查过的永远第一」，决定顺序的是「谁刚被查过」而不是剩余量，
    /// 比 order 更差。
    #[test]
    fn pace_falls_back_to_order_when_only_some_members_have_headroom() {
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily3".into(),
            name: "日常".into(),
            strategy: "pace".into(),
            members: vec![member("a", "m1"), member("b", "m2"), member("c", "m3")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0i64;
        let remaining = |slug: &str| if slug == "c" { None } else if slug == "a" { Some(20.0) } else { Some(80.0) };
        let (ordered, note) = ordered_members(&group, &mut state, &no_usage, &no_resets, &remaining, &no_exhausted, 0, None);
        let slugs: Vec<&str> = ordered.iter().map(|m| m.slug.as_str()).collect();
        assert_eq!(slugs, ["a", "b", "c"], "部分缺失时整体按 order，不按剩余量半截排序");
        let note = note.expect("要说明为什么没按剩余量排");
        assert!(note.contains("已按 order 执行"), "{note}");
        assert!(note.contains("缺少新鲜的额度剩余量"), "{note}");
        assert!(note.contains('1'), "要说出缺了几个：{note}");
    }

    #[test]
    fn smart_and_pace_degrade_to_order_without_snapshots() {
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily".into(),
            name: "日常".into(),
            strategy: "smart".into(),
            members: vec![member("a", "m1"), member("b", "m2")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0i64;
        let (ordered, note) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 0, None);
        assert_eq!(ordered.len(), 2, "降级为 order 仍给出全部成员");
        assert!(note.is_some_and(|n| n.contains("order")), "降级要在 trace 里说明");
        let pace = RoutingGroup { strategy: "pace".into(), ..group.clone() };
        let (ordered, note) = ordered_members(&pace, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 0, None);
        assert_eq!(ordered.len(), 2);
        assert!(note.is_some_and(|n| n.contains("order")));
    }

    #[test]
    fn paused_members_are_skipped_until_their_time() {
        let mut a = member("a", "m1");
        a.paused_until_ms = Some(5_000);
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily".into(),
            name: "日常".into(),
            strategy: "order".into(),
            members: vec![a, member("b", "m2")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0i64;
        // 未到期：跳过 a
        let (ordered, note) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 1_000, None);
        assert_eq!(ordered.len(), 1);
        assert_eq!(ordered[0].slug, "b");
        assert!(note.clone().is_some_and(|n| n.contains("暂停")), "{note:?}");
        // 已到期：恢复
        let (ordered, _) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 9_000, None);
        assert_eq!(ordered.len(), 2);
    }

    #[test]
    fn all_members_paused_falls_back_instead_of_empty() {
        let mut a = member("a", "m1");
        a.paused_until_ms = Some(5_000);
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily".into(),
            name: "日常".into(),
            strategy: "order".into(),
            members: vec![a],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0i64;
        let (ordered, note) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &no_exhausted, 1_000, None);
        assert_eq!(ordered.len(), 1, "全员暂停时不能给空列表");
        assert!(note.clone().is_some_and(|n| n.contains("全部处于暂停")), "{note:?}");
    }

    #[test]
    fn exhausted_members_sink_to_the_end_but_stay() {
        let group = RoutingGroup {
            id: "g".into(),
            slug: "daily".into(),
            name: "日常".into(),
            strategy: "order".into(),
            members: vec![member("a", "m1"), member("b", "m2")],
            created_ms: 0,
            intent: None,
            hide_members: false,
        };
        let mut state = std::collections::HashMap::new();
        let no_usage = |_: &str| 0i64;
        // a 额度用满：降到末尾，但保留在候选里（全员用满时仍要给出候选）
        let exhausted = |slug: &str| slug == "a";
        let (ordered, note) = ordered_members(&group, &mut state, &no_usage, &no_resets, &no_remaining, &exhausted, 0, None);
        assert_eq!(ordered.len(), 2, "不剔除");
        assert_eq!(ordered[0].slug, "b");
        assert_eq!(ordered[1].slug, "a");
        assert!(note.clone().is_some_and(|n| n.contains("额度已用满")), "{note:?}");
    }

    #[test]
    fn expand_walks_nested_groups_and_reports_missing() {
        let nested = vec![member("zcode", "glm-5.3")];
        let members = vec![
            member("group/sub", "ignored"),
            member("kimi", "kimi-k2"),
            member("group/missing", "ignored"),
        ];
        let lookup = |slug: &str| (slug == "sub").then(|| nested.clone());
        let (out, skipped) = expand(&members, 0, &lookup);
        assert_eq!(out.len(), 2, "嵌套成员展开、普通成员保留");
        assert_eq!(out[0].slug, "zcode");
        assert_eq!(out[1].slug, "kimi");
        assert_eq!(skipped.len(), 1, "不存在的子分组要记原因");
    }
}
