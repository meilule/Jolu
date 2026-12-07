import type { AppSettings, IslandLinkageDto } from "./api.ts"
import type { CapsulePresetId } from "./islandPresets.ts"
import { t } from "../i18n/core.ts"

export type CapsuleStudioState = "route" | "warn" | "dock" | "theater" | "orb"
export type ClassicStudioState = "collapsed" | "expanded" | "docked"

export type TutorialBeatId =
  // 写入流向
  | "stream"
  | "stack"
  | "reroute"
  // 额度预警
  | "rising"
  | "alert"
  | "fallback"
  // 贴边停靠
  | "drag_to_edge"
  | "dock_state"
  | "automation"
  // 小剧场
  | "props"
  | "confetti"
  | "poke"
  | "recap"
  // 独立圆球
  | "pull_out"
  | "wheel_360"
  | "touch_play"
  | "edge_and_recall"

export interface TutorialBeat {
  id: TutorialBeatId
  stepNum: string
  title: string
  /** 面向用户的直白操作 / 触发条件提示 */
  gesture: string
  /** 这一步正在演示什么效果 */
  detail: string
  /** 当前开关配置下该能力是否处于开启状态 */
  active: boolean
  /** 本步骤自动演示时长（毫秒） */
  durationMs: number
}

export type DemoCueAction =
  | "route_flow"
  | "reroute_flash"
  | "multi_stack"
  | "warn_fallback"
  | "dock_snap"
  | "automation_bubble"
  | "props_coffee"
  | "confetti_burst"
  | "poke_demo"
  | "daily_recap"
  | "orb_detach"
  | "orb_recall"
  | "orb_sound"
  | "orb_touch"
  | "orb_auto_hide"
  | "calm_dnd"
  | "preset_applied"

export interface DemoSpotlightSpec {
  state: CapsuleStudioState
  beatId: TutorialBeatId
  action: DemoCueAction
  badge: string
  enabled: boolean
}

export interface DemoSpotlightCue extends DemoSpotlightSpec {
  id: number
}

export interface EnabledCapsuleScene {
  id: CapsuleStudioState
  num: string
  label: string
  summary: string
}

export interface SceneFeatureChip {
  key: string
  label: string
  on: boolean
}

export type DemoSettingsSlice = Pick<AppSettings, "dock_enabled" | "island_horizontal_dock_full" | "dnd">

export type SwitchSpotlightInput =
  | { key: "show_route_flow"; value: boolean }
  | { key: "route_feedback"; value: boolean }
  | { key: "multi_tool_stack"; value: boolean }
  | { key: "quota_warn_percent"; value: number }
  | { key: "quota_suggest_fallback"; value: boolean }
  | { key: "automation_bubble"; value: boolean }
  | { key: "props_theater"; value: boolean }
  | { key: "milestone_confetti"; value: boolean }
  | { key: "poke_reaction"; value: boolean }
  | { key: "daily_recap"; value: boolean }
  | { key: "bot_orb_enabled"; value: boolean }
  | { key: "bot_orb_sound"; value: boolean }
  | { key: "bot_orb_touch_play"; value: boolean }
  | { key: "bot_orb_auto_hide"; value: boolean }
  | { key: "dock_enabled"; value: boolean }
  | { key: "island_horizontal_dock_full"; value: boolean }
  | { key: "dnd"; value: boolean }
  | { key: "bot_all"; value: boolean }
  | { key: "preset"; value: CapsulePresetId }

/**
 * 根据当前实际开启的设置开关，动态生成胶囊灵动岛的演示幕列表。
 * 关闭的整块能力（如小剧场、贴边停靠或独立圆球）会自动从轮播中跳过，让演示与真实开启状态一致。
 */
export function buildEnabledCapsuleScenes(
  settings: DemoSettingsSlice,
  linkage: IslandLinkageDto,
): EnabledCapsuleScene[] {
  const raw: Omit<EnabledCapsuleScene, "num">[] = [
    {
      id: "route",
      label: linkage.show_route_flow ? t("路由流向") : t("极简 Token"),
      summary: linkage.show_route_flow
        ? linkage.multi_tool_stack
          ? t("多工具流向与实时增量")
          : t("实时流向与 Token 增量")
        : t("仅保留账号名与今日用量"),
    },
  ]

  if (linkage.route_feedback || linkage.quota_suggest_fallback) {
    raw.push({
      id: "warn",
      label: t("额度预警"),
      summary: linkage.quota_suggest_fallback
        ? t("达 {percent}% 预警并推荐接替来源", { percent: linkage.quota_warn_percent ?? 80 })
        : t("达 {percent}% 触发水位提醒", { percent: linkage.quota_warn_percent ?? 80 }),
    })
  }

  if (settings.dock_enabled || linkage.automation_bubble) {
    raw.push({
      id: "dock",
      label: settings.dock_enabled ? t("贴边停靠") : t("任务气泡"),
      summary: settings.dock_enabled
        ? settings.island_horizontal_dock_full !== false
          ? t("顶底贴边常显完整胶囊")
          : t("贴边自动收起为小耳")
        : t("自动化等额度分离气泡"),
    })
  }

  if (
    linkage.props_theater ||
    linkage.milestone_confetti ||
    linkage.poke_reaction ||
    linkage.daily_recap
  ) {
    raw.push({
      id: "theater",
      label: t("小剧场"),
      summary: linkage.props_theater
        ? t("道具登场与里程碑彩蛋")
        : linkage.daily_recap
          ? t("傍晚回顾与互动反馈")
          : t("Bot 互动彩蛋"),
    })
  }

  if (linkage.bot_orb_enabled) {
    raw.push({
      id: "orb",
      label: t("独立圆球"),
      summary: linkage.bot_orb_auto_hide
        ? t("拖出悬浮桌宠 · 360° 轮盘与半隐")
        : t("拖出悬浮桌宠 · 360° 三盘轮盘"),
    })
  }

  return raw.map((item, idx) => ({ ...item, num: String(idx + 1) }))
}

/**
 * 为每个演示幕构建完整的分步教学剧本：
 * 每一步都有明确的手势/触发方式与实时效果说明，并随用户实际开关状态自动切换「开启演示」或「已关闭对照」。
 */
export function buildSceneTutorialBeats(
  state: CapsuleStudioState,
  settings: DemoSettingsSlice,
  linkage: IslandLinkageDto,
): TutorialBeat[] {
  const warnAt = linkage.quota_warn_percent ?? 80

  if (state === "route") {
    const flowOn = Boolean(linkage.show_route_flow)
    const stackOn = Boolean(flowOn && linkage.multi_tool_stack)
    const feedbackOn = Boolean(linkage.route_feedback)
    return [
      {
        id: "stream",
        stepNum: "01",
        title: flowOn ? t("实时请求流向") : t("极简 Token 常驻"),
        gesture: t("触发：AI 工具发起对话"),
        detail: flowOn
          ? t("胶囊即时展开「工具 → 分组 · 账号 + Token 增量」，Bot 绿眼同步扫视数据流")
          : t("已关闭流向图：胶囊保持最短宽幅，仅静默展示账号名与今日累计用量"),
        active: flowOn,
        durationMs: 3600,
      },
      {
        id: "stack",
        stepNum: "02",
        title: t("多工具并发叠放"),
        gesture: t("触发：Claude 与 Codex 同时写入"),
        detail: stackOn
          ? t("多个 AI 工具同时工作时，左侧自动叠放最多 3 枚工具图标，一眼看清并发状态")
          : t("已关闭多工具叠放：并发写入时只展示当前主工具图标，界面更安静"),
        active: stackOn,
        durationMs: 3600,
      },
      {
        id: "reroute",
        stepNum: "03",
        title: t("上游限流改道提示"),
        gesture: t("触发：上游 429 拒绝或自动改道"),
        detail: feedbackOn
          ? t("上游异常时胶囊橙色变形 1.5 秒提示「已自动改道 Codex」，随后自动恢复绿态")
          : t("已关闭改道变形：中转仍会默默切换备用路线，但胶囊不再弹出 1.5 秒提示"),
        active: feedbackOn,
        durationMs: 4000,
      },
    ]
  }

  if (state === "warn") {
    const fallbackOn = Boolean(linkage.quota_suggest_fallback)
    const feedbackOn = Boolean(linkage.route_feedback)
    return [
      {
        id: "rising",
        stepNum: "01",
        title: t("水位逼近 {percent}% 阈值", { percent: warnAt }),
        gesture: t("规则：5h 用量达到 {percent}% 自动警戒", { percent: warnAt }),
        detail: t("Bot 外圈 5 小时进度环随消耗平滑推进，到达 {percent}% 时从薄荷绿转为琥珀橙", { percent: warnAt }),
        active: true,
        durationMs: 3400,
      },
      {
        id: "alert",
        stepNum: "02",
        title: t("高水位告警微表情"),
        gesture: t("自动状态：免打扰下自动降噪"),
        detail: feedbackOn
          ? t("Bot 切为担忧表情并点亮琥珀光晕，胶囊提示「5h 额度 {percent}% · 高水位」", { percent: warnAt })
          : t("改道与提醒动画已关闭：仅以静态琥珀数字提醒水位，不触发告警微动画"),
        active: feedbackOn,
        durationMs: 3400,
      },
      {
        id: "fallback",
        stepNum: "03",
        title: t("推荐接替来源 · 一键改用"),
        gesture: t("操作：点击右侧气泡「改用」"),
        detail: fallbackOn
          ? t("右侧弹出同分组有余量的接替账号气泡，点一下立即优先切往 Codex 继续写码")
          : t("已关闭接替推荐：触发预警时不弹出右侧接替气泡，保持单胶囊紧凑形态"),
        active: fallbackOn,
        durationMs: 4000,
      },
    ]
  }

  if (state === "dock") {
    const dockOn = Boolean(settings.dock_enabled)
    const fullOn = dockOn && settings.island_horizontal_dock_full !== false
    const autoOn = Boolean(linkage.automation_bubble)
    return [
      {
        id: "drag_to_edge",
        stepNum: "01",
        title: dockOn ? t("拖至边缘自动磁吸") : t("仅自由悬浮定位"),
        gesture: t("操作：按住胶囊空白处拖向屏幕顶/侧边"),
        detail: dockOn
          ? t("靠近屏幕顶边、底边或左右边缘时亮起磁吸导轨，松手即贴边对齐不遮代码")
          : t("已关闭贴边停靠：胶囊可停留在桌面任意位置，拖到边缘不会自动吸附"),
        active: dockOn,
        durationMs: 3800,
      },
      {
        id: "dock_state",
        stepNum: "02",
        title: fullOn ? t("上下贴边保持完整") : t("贴边收起小耳 · 悬停探出"),
        gesture: fullOn ? t("当前策略：顶/底贴边常显完整胶囊") : t("操作：鼠标移至边缘小耳 150ms"),
        detail: !dockOn
          ? t("请先开启「贴边停靠」后再调整上下贴边形态")
          : fullOn
            ? t("停靠屏幕顶部或底部时保持完整信息条（左右贴边仍自动缩成迷你小耳）")
            : t("停靠后自动收成 48px 极小贴边耳，光标轻轻悬停即弹簧滑出完整胶囊"),
        active: dockOn,
        durationMs: 3800,
      },
      {
        id: "automation",
        stepNum: "03",
        title: t("自动化等额度气泡"),
        gesture: t("触发：定时自动化任务排队等待恢复"),
        detail: autoOn
          ? t("定时任务因额度不足暂停时，胶囊旁弹分离气泡提醒等待倒计时，恢复后自动续跑")
          : t("已关闭自动化气泡：任务仍在后台静默等待续跑，但不再在胶囊旁弹出分离气泡"),
        active: autoOn,
        durationMs: 3600,
      },
    ]
  }

  if (state === "theater") {
    const propsOn = Boolean(linkage.props_theater)
    const confettiOn = Boolean(linkage.milestone_confetti)
    const pokeOn = Boolean(linkage.poke_reaction)
    const recapOn = Boolean(linkage.daily_recap)
    return [
      {
        id: "props",
        stepNum: "01",
        title: t("Bot 道具与小剧场"),
        gesture: t("触发：签到、额度重置或深夜加班"),
        detail: propsOn
          ? t("特殊时刻 Bot 会拿出热咖啡等小道具并弹出暖心气泡，每次只轻柔登场一次")
          : t("已关闭道具小剧场：Bot 不再佩戴咖啡等场景道具，也不弹出剧场气泡"),
        active: propsOn,
        durationMs: 3600,
      },
      {
        id: "confetti",
        stepNum: "02",
        title: t("里程碑彩带庆祝"),
        gesture: t("触发：今日 Token 首次越过 1M / 10M"),
        detail: confettiOn
          ? t("累计用量突破百万级里程碑时，胶囊上方撒出轻量彩带并点亮突破勋章")
          : t("已关闭里程碑彩带：达到 1M / 10M 时仅安静累计数字，不触发庆祝粒子"),
        active: confettiOn,
        durationMs: 3600,
      },
      {
        id: "poke",
        stepNum: "03",
        title: t("戳一戳眨眼 / 连戳挤眼"),
        gesture: t("操作：单击 Bot 眨眼 · 连戳 3 次挤眼 > <"),
        detail: pokeOn
          ? t("空闲时轻点 Bot 头部会开心眨眼跳动，连续戳 3 次会害羞挤眼（告警期自动静音）")
          : t("已关闭戳一戳反应：点击 Bot 仅做常规交互，不触发眨眼与挤眼彩蛋"),
        active: pokeOn,
        durationMs: 4000,
      },
      {
        id: "recap",
        stepNum: "04",
        title: t("傍晚今日回顾与成就"),
        gesture: t("触发：18:00 后空闲满 30 分钟"),
        detail: recapOn
          ? t("结束一天编码稍作休息时，轻巧弹出今日 Token 总结与已解锁成就卡")
          : t("已关闭今日回顾：傍晚空闲时不主动弹出总结卡片"),
        active: recapOn,
        durationMs: 3600,
      },
    ]
  }

  // state === "orb"
  const orbOn = Boolean(linkage.bot_orb_enabled)
  const soundOn = orbOn && Boolean(linkage.bot_orb_sound) && !settings.dnd
  const touchOn = orbOn && Boolean(linkage.bot_orb_touch_play)
  const autoHideOn = orbOn && Boolean(linkage.bot_orb_auto_hide)
  return [
    {
      id: "pull_out",
      stepNum: "01",
      title: orbOn ? t("按住 Bot 拉丝拖出圆球") : t("独立圆球总开关已关闭"),
      gesture: orbOn ? t("操作：按住胶囊左侧 Bot 拖动 ≥ 36px") : t("开启下方「允许拖出独立圆球」体验"),
      detail: orbOn
        ? soundOn
          ? t("拉开弹性牵引丝达到阈值后「啵！」一声脱壳，化作 1:1 独立圆形悬浮桌宠（含轻音效）")
          : t("拉开弹性牵引丝达到阈值后平滑脱壳，化作 1:1 独立圆形悬浮桌宠（当前为静音）")
        : t("关闭总开关后无法从胶囊拖出，已外出的独立圆球也会立刻自动召回主胶囊"),
      active: orbOn,
      durationMs: 4200,
    },
    {
      id: "wheel_360",
      stepNum: "02",
      title: t("长按呼出 360° 三盘轮盘"),
      gesture: t("操作：长按圆球 380ms · 滚轮切 3 盘 · 点中心关闭"),
      detail: orbOn
        ? t("6 枚圆形图标沿 360° 展开（AI 效能 / 桌宠互动 / 轻工具），松手即触发，点中心或失焦秒关")
        : t("需先开启「允许拖出独立圆球」后，才能在独立圆球上呼出 360° 三盘轮盘"),
      active: orbOn,
      durationMs: 4400,
    },
    {
      id: "touch_play",
      stepNum: "03",
      title: t("桌宠触摸彩蛋"),
      gesture: t("操作：轻揉 600ms 摸头杀 · 连戳 3 次 360° 翻滚"),
      detail: !orbOn
        ? t("需先开启「允许拖出独立圆球」")
        : touchOn
          ? t("轻揉圆球触发弯月眼「摸头杀」，快速来回摇晃会摇晕，连点 3 次原地 360° 翻滚")
          : t("已关闭触摸彩蛋：不再触发摸头、摇晕与翻滚，但完整保留自由拖动与 360° 轮盘"),
      active: touchOn,
      durationMs: 4200,
    },
    {
      id: "edge_and_recall",
      stepNum: "04",
      title: autoHideOn ? t("靠边半隐与 60px 磁吸回巢") : t("60px 磁吸回巢（半隐已关）"),
      gesture: t("操作：拖近屏幕边缘避让 · 拖回主胶囊 60px 内吸回"),
      detail: !orbOn
        ? t("需先开启「允许拖出独立圆球」")
        : autoHideOn
          ? t("贴近屏边或全屏游戏/视频时自动侧身半隐；拖回主胶囊 60px 内即「咻」地磁吸回巢")
          : t("已关闭靠边半隐（圆球始终完整显示）；拖回主胶囊 60px 内仍可一键磁吸回巢"),
      active: orbOn,
      durationMs: 4400,
    },
  ]
}

/** 当前预览场景对应的功能开关微标，随开关即时点亮/置灰 */
export function buildSceneFeatureChips(
  state: CapsuleStudioState,
  settings: DemoSettingsSlice,
  linkage: IslandLinkageDto,
): SceneFeatureChip[] {
  if (state === "route") {
    return [
      { key: "show_route_flow", label: t("流向图"), on: Boolean(linkage.show_route_flow) },
      {
        key: "multi_tool_stack",
        label: t("多工具叠放"),
        on: Boolean(linkage.show_route_flow && linkage.multi_tool_stack),
      },
      { key: "route_feedback", label: t("改道提示"), on: Boolean(linkage.route_feedback) },
    ]
  }
  if (state === "warn") {
    return [
      { key: "quota_warn_percent", label: t("阈值 {percent}%", { percent: linkage.quota_warn_percent ?? 80 }), on: true },
      { key: "route_feedback", label: t("改道变形"), on: Boolean(linkage.route_feedback) },
      { key: "quota_suggest_fallback", label: t("接替推荐"), on: Boolean(linkage.quota_suggest_fallback) },
    ]
  }
  if (state === "dock") {
    return [
      { key: "dock_enabled", label: t("贴边吸附"), on: Boolean(settings.dock_enabled) },
      {
        key: "island_horizontal_dock_full",
        label: settings.island_horizontal_dock_full !== false ? t("顶底常显") : t("顶底收起"),
        on: Boolean(settings.dock_enabled && settings.island_horizontal_dock_full !== false),
      },
      { key: "automation_bubble", label: t("自动化气泡"), on: Boolean(linkage.automation_bubble) },
    ]
  }
  if (state === "theater") {
    return [
      { key: "props_theater", label: t("道具剧场"), on: Boolean(linkage.props_theater) },
      { key: "milestone_confetti", label: t("里程碑彩带"), on: Boolean(linkage.milestone_confetti) },
      { key: "poke_reaction", label: t("戳一戳"), on: Boolean(linkage.poke_reaction) },
      { key: "daily_recap", label: t("今日回顾"), on: Boolean(linkage.daily_recap) },
    ]
  }
  const orbOn = Boolean(linkage.bot_orb_enabled)
  const soundMutedByDnd = orbOn && Boolean(linkage.bot_orb_sound) && Boolean(settings.dnd)
  return [
    { key: "bot_orb_enabled", label: t("拖出圆球"), on: orbOn },
    {
      key: "bot_orb_sound",
      label: soundMutedByDnd ? t("免打扰静音") : t("互动音效"),
      on: orbOn && Boolean(linkage.bot_orb_sound) && !settings.dnd,
    },
    { key: "bot_orb_touch_play", label: t("触摸彩蛋"), on: orbOn && Boolean(linkage.bot_orb_touch_play) },
    { key: "bot_orb_auto_hide", label: t("靠边半隐"), on: orbOn && Boolean(linkage.bot_orb_auto_hide) },
  ]
}

/** 拨动设置项时，把顶部舞台精准切到对应演示幕与具体教程步骤，播放该功能的聚焦演示 */
export function resolveSwitchSpotlight(input: SwitchSpotlightInput): DemoSpotlightSpec {
  switch (input.key) {
    case "show_route_flow":
      return {
        state: "route",
        beatId: "stream",
        action: "route_flow",
        badge: input.value ? t("已开启 · 实时路由流向") : t("已关闭 · 切换极简 Token 态"),
        enabled: input.value,
      }
    case "route_feedback":
      return {
        state: "route",
        beatId: "reroute",
        action: "reroute_flash",
        badge: input.value ? t("已开启 · 改道自动变形提示") : t("已关闭 · 改道保持静默"),
        enabled: input.value,
      }
    case "multi_tool_stack":
      return {
        state: "route",
        beatId: "stack",
        action: "multi_stack",
        badge: input.value ? t("已开启 · 多工具叠放") : t("已关闭 · 仅显示单工具"),
        enabled: input.value,
      }
    case "quota_warn_percent":
      return {
        state: "warn",
        beatId: "alert",
        action: "warn_fallback",
        badge: t("预警阈值已设为 {percent}%", { percent: input.value }),
        enabled: true,
      }
    case "quota_suggest_fallback":
      return {
        state: "warn",
        beatId: "fallback",
        action: "warn_fallback",
        badge: input.value ? t("已开启 · 预警推荐接替来源") : t("已关闭 · 预警不弹接替泡"),
        enabled: input.value,
      }
    case "dock_enabled":
      return {
        state: "dock",
        beatId: "drag_to_edge",
        action: "dock_snap",
        badge: input.value ? t("已开启 · 拖至边缘磁吸停靠") : t("已关闭 · 仅自由悬浮"),
        enabled: input.value,
      }
    case "island_horizontal_dock_full":
      return {
        state: "dock",
        beatId: "dock_state",
        action: "dock_snap",
        badge: input.value ? t("顶底贴边 · 保持完整胶囊") : t("顶底贴边 · 自动收起小图标"),
        enabled: input.value,
      }
    case "automation_bubble":
      return {
        state: "dock",
        beatId: "automation",
        action: "automation_bubble",
        badge: input.value ? t("已开启 · 自动化等额度气泡") : t("已关闭 · 隐藏等待气泡"),
        enabled: input.value,
      }
    case "props_theater":
      return {
        state: "theater",
        beatId: "props",
        action: "props_coffee",
        badge: input.value ? t("已开启 · Bot 道具小剧场") : t("已关闭 · 隐藏道具与剧场泡"),
        enabled: input.value,
      }
    case "milestone_confetti":
      return {
        state: "theater",
        beatId: "confetti",
        action: "confetti_burst",
        badge: input.value ? t("已开启 · 里程碑彩带") : t("已关闭 · 突破不撒彩带"),
        enabled: input.value,
      }
    case "poke_reaction":
      return {
        state: "theater",
        beatId: "poke",
        action: "poke_demo",
        badge: input.value ? t("已开启 · 戳一戳眨眼反应") : t("已关闭 · 点击 Bot 静默"),
        enabled: input.value,
      }
    case "daily_recap":
      return {
        state: "theater",
        beatId: "recap",
        action: "daily_recap",
        badge: input.value ? t("已开启 · 今日回顾与成就") : t("已关闭 · 不弹今日回顾卡"),
        enabled: input.value,
      }
    case "bot_all":
      return {
        state: "theater",
        beatId: input.value ? "confetti" : "props",
        action: input.value ? "confetti_burst" : "props_coffee",
        badge: input.value ? t("已开启全部 Bot 互动彩蛋") : t("已静默全部 Bot 互动彩蛋"),
        enabled: input.value,
      }
    case "bot_orb_enabled":
      return {
        state: "orb",
        beatId: "pull_out",
        action: input.value ? "orb_detach" : "orb_recall",
        badge: input.value ? t("已开启 · 拖出独立 Bot 圆球") : t("已关闭 · 自动召回圆球"),
        enabled: input.value,
      }
    case "bot_orb_sound":
      return {
        state: "orb",
        beatId: "pull_out",
        action: "orb_sound",
        badge: input.value ? t("已开启 · 圆球互动音效") : t("已静音 · 圆球不再发声"),
        enabled: input.value,
      }
    case "bot_orb_touch_play":
      return {
        state: "orb",
        beatId: "touch_play",
        action: "orb_touch",
        badge: input.value ? t("已开启 · 摸头 / 翻滚彩蛋") : t("已关闭 · 仅保留拖拽与轮盘"),
        enabled: input.value,
      }
    case "bot_orb_auto_hide":
      return {
        state: "orb",
        beatId: "edge_and_recall",
        action: "orb_auto_hide",
        badge: input.value ? t("已开启 · 靠边半隐防打扰") : t("已关闭 · 圆球始终完整可见"),
        enabled: input.value,
      }
    case "dnd":
      return {
        state: "route",
        beatId: "stream",
        action: "calm_dnd",
        badge: input.value ? t("免打扰已开 · 动效与音效自动降噪") : t("免打扰已关 · 恢复实时提醒"),
        enabled: !input.value,
      }
    case "preset":
      return {
        state: input.value === "default" ? "theater" : "route",
        beatId: input.value === "default" ? "props" : "stream",
        action: "preset_applied",
        badge:
          input.value === "default"
            ? t("已套用「灵动默认」· 全功能开启")
            : input.value === "focus"
              ? t("已套用「专注编码」· 留流向关彩蛋")
              : t("已套用「极简安静」· 仅留双环与 Token"),
        enabled: true,
      }
  }
}
