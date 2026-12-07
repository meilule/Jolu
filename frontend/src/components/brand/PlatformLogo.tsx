import { Code, Hexagon } from "lucide-react"
import { cn } from "@/lib/utils"
import { useI18n } from "@/i18n"
import type { ProviderId } from "@/lib/providerCatalog"
import antigravityLogo from "@/assets/platforms/antigravity.svg"
import baiducloudLogo from "@/assets/platforms/baiducloud.svg"
import claudeLogo from "@/assets/platforms/claude.svg"
import croliLogo from "@/assets/platforms/croli.png"
import deepseekLogo from "@/assets/platforms/deepseek.svg"
import fireworksLogo from "@/assets/platforms/fireworks.svg"
import geminiLogo from "@/assets/platforms/gemini.svg"
import huaweicloudLogo from "@/assets/platforms/huaweicloud.svg"
import kimiLogo from "@/assets/platforms/kimi.svg"
import kimiDarkLogo from "@/assets/platforms/kimi-dark.svg"
import minimaxLogo from "@/assets/platforms/minimax.svg"
import modelscopeLogo from "@/assets/platforms/modelscope.svg"
import opencodeLogo from "@/assets/platforms/opencode.svg"
import opencodeDarkLogo from "@/assets/platforms/opencode-dark.svg"
import openrouterLogo from "@/assets/platforms/openrouter.svg"
import qoderLogo from "@/assets/platforms/qoder.svg"
import qwenLogo from "@/assets/platforms/qwen.svg"
import siliconflowLogo from "@/assets/platforms/siliconflow.svg"
import stepfunLogo from "@/assets/platforms/stepfun.svg"
import tencentcloudLogo from "@/assets/platforms/tencentcloud.svg"
import togetherLogo from "@/assets/platforms/together.svg"
import traeLogo from "@/assets/platforms/trae.svg"
import volcengineLogo from "@/assets/platforms/volcengine.svg"
import workbuddyLogo from "@/assets/platforms/workbuddy.svg"
import zcodeLogo from "@/assets/platforms/zcode.png"
import piLogo from "@/assets/agents/pi.svg"

/**
 * 平台 / 厂商标识。
 *
 * 彩色、带渐变或近期改版的品牌直接使用 Lobe Icons 静态 SVG；只有纯黑白的
 * Ollama / LM Studio / Groq 和需要跟随主题的 OpenAI / xAI 等继续内嵌单色
 * 路径。品牌图形与商标归各自厂商所有，来源见 assets/platforms/README.md。
 */

const CODEX_D =
  "M57.44197 27.41876c0.55309-1.42222 0.94815-3.31852 0.94815-5.7679 0-7.34815-6.00494-15.96049-16.11851-15.96049-0.47407 0-0.94815 0-1.50124 0.07901-2.68642-3.31852-6.79506-5.60988-11.45679-5.7679l-0.86913 0c-6.32099-0.07901-12.64198 3.00247-16.03951 10.58765-5.92593 1.2642-12.1679 6.4-12.40494 15.24939 0 3.95062 1.2642 7.58519 3.23951 10.74567-0.47407 1.50124-0.86914 3.08149-0.86914 5.29384 0 7.50617 5.45185 16.51358 16.19753 16.51357l1.8963-0.079c2.21235 2.68641 6.08395 5.76789 11.85185 5.76789l1.58025 0c5.21481-0.07901 11.37778-2.76543 14.22222-10.50864 6.71605-1.34321 12.56296-7.19013 12.64197-16.03951 0-3.55556-1.18518-7.11111-3.31851-10.11358z m-15.4074-17.06666c6.08395-0.15803 11.85185 4.66173 11.77284 11.14074 0 0.6321-0.07901 1.26419-0.15803 2.13333l-12.64197-7.50617c-0.79012-0.31605-1.81729-0.71111-3.16049 0.07901l-13.59013 7.74321 0-4.97778c0-0.55309 0.31605-0.86914 0.47407-0.86914l11.61482-6.47901c1.50124-0.71111 3.23951-1.2642 5.68889-1.26419z m-5.53087 18.88395l0 5.60987c0 0.71111-0.31605 0.94815-0.63209 1.10618l-4.89877 2.68642c-0.23704 0.07901-0.6321 0.23704-1.10617-0.07901l-5.05679-2.92346c-0.55309-0.31605-0.55309-0.55308-0.55309-1.18519l0-5.29382c0-0.86914 0.23704-0.94815 0.6321-1.18519l4.81975-2.76543c0.39506-0.31605 0.86914-0.23704 1.02716-0.07902l5.0568 3.00247c0.55309 0.39506 0.63209 0.31605 0.7111 1.10618z m-11.85185-24.01976c1.10617-0.31605 2.05432-0.47407 3.23951-0.47407 2.29136 0 4.42469 0.55309 6.95308 2.29136-0.71111 0.23704-1.34321 0.6321-1.97531 0.94815l-10.82468 6.32098c-0.55308 0.31605-1.42222 1.18519-1.42223 2.37037l0 16.51359-4.02963-2.29137c-0.23704-0.15802-0.6321-0.55308-0.63209-1.10617l0-12.72098c0-0.47408 0.07901-1.8963 0.39506-3.23951 1.02716-4.10864 4.5037-7.50617 8.29629-8.61235z m-20.30617 21.25432c0-4.34568 2.68642-8.69136 6.95309-10.58765 0 0.23704 0 0.6321 0 0.86914l0 13.51111c0 0.79012 0.31605 1.97531 1.50123 2.6074l14.0642 7.98025-4.10865 2.37037c-0.31605 0.23704-0.86913 0.31605-1.26419 0.07901l-11.45679-6.71605c-2.60741-1.58025-5.7679-5.45185-5.68889-10.11358z m13.98519 27.18025c-5.7679 0-11.14074-4.66173-11.37778-11.21975l0.15802-2.37037 12.48395 7.74321c0.79012 0.47407 1.97531 0.86913 3.31852 0.07901l13.59012-8.21728 0 4.89877c0 0.6321-0.31605 0.71111-0.79012 1.02716l-11.06173 6.32098c-1.73827 0.94815-3.63457 1.73827-6.32098 1.73827z m14.38024 5.7679c-2.21235 0-4.5037-0.63209-7.0321-2.52839 1.34321-0.55309 8.13827-4.26667 12.95803-7.11111 0.94815-0.47407 1.42222-1.58025 1.42222-2.44938l0-16.5926 4.10864 2.29136c0.23703 0.15802 0.55308 0.55309 0.47408 1.10618l0 13.11604c0 6.47901-5.05679 12.1679-11.93087 12.1679z m16.51358-11.06172l0.07902-1.2642 0-13.59012c0-0.79012-0.39507-1.81729-1.34321-2.37038l-14.14322-8.45432 4.02964-2.37037c0.15802-0.07901 0.79012-0.55309 1.65925 0l10.66667 6.71605c2.68642 1.65926 6.24198 5.21482 6.24198 10.50864 0 4.26667-2.68642 8.84938-7.19013 10.8247z"

const GROK_D = "M9.27 15.29l7.978-5.897c.391-.29.95-.177 1.137.272.98 2.369.542 5.215-1.41 7.169-1.951 1.954-4.667 2.382-7.149 1.406l-2.711 1.257c3.889 2.661 8.611 2.003 11.562-.953 2.341-2.344 3.066-5.539 2.388-8.42l.006.007c-.983-4.232.242-5.924 2.75-9.383.06-.082.12-.164.179-.248l-3.301 3.305v-.01L9.267 15.292M7.623 16.723c-2.792-2.67-2.31-6.801.071-9.184 1.761-1.763 4.647-2.483 7.166-1.425l2.705-1.25a7.808 7.808 0 00-1.829-1A8.975 8.975 0 005.984 5.83c-2.533 2.536-3.33 6.436-1.962 9.764 1.022 2.487-.653 4.246-2.34 6.022-.599.63-1.199 1.259-1.682 1.925l7.62-6.815"

const OLLAMA_D =
  "M16.361 10.26a.894.894 0 0 0-.558.47l-.072.148.001.207c0 .193.004.217.059.353.076.193.152.312.291.448.24.238.51.3.872.205a.86.86 0 0 0 .517-.436.752.752 0 0 0 .08-.498c-.064-.453-.33-.782-.724-.897a1.06 1.06 0 0 0-.466 0zm-9.203.005c-.305.096-.533.32-.65.639a1.187 1.187 0 0 0-.06.52c.057.309.31.59.598.667.362.095.632.033.872-.205.14-.136.215-.255.291-.448.055-.136.059-.16.059-.353l.001-.207-.072-.148a.894.894 0 0 0-.565-.472 1.02 1.02 0 0 0-.474.007Zm4.184 2c-.131.071-.223.25-.195.383.031.143.157.288.353.407.105.063.112.072.117.136.004.038-.01.146-.029.243-.02.094-.036.194-.036.222.002.074.07.195.143.253.064.052.076.054.255.059.164.005.198.001.264-.03.169-.082.212-.234.15-.525-.052-.243-.042-.28.087-.355.137-.08.281-.219.324-.314a.365.365 0 0 0-.175-.48.394.394 0 0 0-.181-.033c-.126 0-.207.03-.355.124l-.085.053-.053-.032c-.219-.13-.259-.145-.391-.143a.396.396 0 0 0-.193.032zm.39-2.195c-.373.036-.475.05-.654.086-.291.06-.68.195-.951.328-.94.46-1.589 1.226-1.787 2.114-.04.176-.045.234-.045.53 0 .294.005.357.043.524.264 1.16 1.332 2.017 2.714 2.173.3.033 1.596.033 1.896 0 1.11-.125 2.064-.727 2.493-1.571.114-.226.169-.372.22-.602.039-.167.044-.23.044-.523 0-.297-.005-.355-.045-.531-.288-1.29-1.539-2.304-3.072-2.497a6.873 6.873 0 0 0-.855-.031zm.645.937a3.283 3.283 0 0 1 1.44.514c.223.148.537.458.671.662.166.251.26.508.303.82.02.143.01.251-.043.482-.08.345-.332.705-.672.957a3.115 3.115 0 0 1-.689.348c-.382.122-.632.144-1.525.138-.582-.006-.686-.01-.853-.042-.57-.107-1.022-.334-1.35-.68-.264-.28-.385-.535-.45-.946-.03-.192.025-.509.137-.776.136-.326.488-.73.836-.963.403-.269.934-.46 1.422-.512.187-.02.586-.02.773-.002zm-5.503-11a1.653 1.653 0 0 0-.683.298C5.617.74 5.173 1.666 4.985 2.819c-.07.436-.119 1.04-.119 1.503 0 .544.064 1.24.155 1.721.02.107.031.202.023.208a8.12 8.12 0 0 1-.187.152 5.324 5.324 0 0 0-.949 1.02 5.49 5.49 0 0 0-.94 2.339 6.625 6.625 0 0 0-.023 1.357c.091.78.325 1.438.727 2.04l.13.195-.037.064c-.269.452-.498 1.105-.605 1.732-.084.496-.095.629-.095 1.294 0 .67.009.803.088 1.266.095.555.288 1.143.503 1.534.071.128.243.393.264.407.007.003-.014.067-.046.141a7.405 7.405 0 0 0-.548 1.873c-.062.417-.071.552-.071.991 0 .56.031.832.148 1.279L3.42 24h1.478l-.05-.091c-.297-.552-.325-1.575-.068-2.597.117-.472.25-.819.498-1.296l.148-.29v-.177c0-.165-.003-.184-.057-.293a.915.915 0 0 0-.194-.25 1.74 1.74 0 0 1-.385-.543c-.424-.92-.506-2.286-.208-3.451.124-.486.329-.918.544-1.154a.787.787 0 0 0 .223-.531c0-.195-.07-.355-.224-.522a3.136 3.136 0 0 1-.817-1.729c-.14-.96.114-2.005.69-2.834.563-.814 1.353-1.336 2.237-1.475.199-.033.57-.028.776.01.226.04.367.028.512-.041.179-.085.268-.19.374-.431.093-.215.165-.333.36-.576.234-.29.46-.489.822-.729.413-.27.884-.467 1.352-.561.17-.035.25-.04.569-.04.319 0 .398.005.569.04a4.07 4.07 0 0 1 1.914.997c.117.109.398.457.488.602.034.057.095.177.132.267.105.241.195.346.374.43.14.068.286.082.503.045.343-.058.607-.053.943.016 1.144.23 2.14 1.173 2.581 2.437.385 1.108.276 2.267-.296 3.153-.097.15-.193.27-.333.419-.301.322-.301.722-.001 1.053.493.539.801 1.866.708 3.036-.062.772-.26 1.463-.533 1.854a2.096 2.096 0 0 1-.224.258.916.916 0 0 0-.194.25c-.054.109-.057.128-.057.293v.178l.148.29c.248.476.38.823.498 1.295.253 1.008.231 2.01-.059 2.581a.845.845 0 0 0-.044.098c0 .006.329.009.732.009h.73l.02-.074.036-.134c.019-.076.057-.3.088-.516.029-.217.029-1.016 0-1.258-.11-.875-.295-1.57-.597-2.226-.032-.074-.053-.138-.046-.141.008-.005.057-.074.108-.152.376-.569.607-1.284.724-2.228.031-.26.031-1.378 0-1.628-.083-.645-.182-1.082-.348-1.525a6.083 6.083 0 0 0-.329-.7l-.038-.064.131-.194c.402-.604.636-1.262.727-2.04a6.625 6.625 0 0 0-.024-1.358 5.512 5.512 0 0 0-.939-2.339 5.325 5.325 0 0 0-.95-1.02 8.097 8.097 0 0 1-.186-.152.692.692 0 0 1 .023-.208c.208-1.087.201-2.443-.017-3.503-.19-.924-.535-1.658-.98-2.082-.354-.338-.716-.482-1.15-.455-.996.059-1.8 1.205-2.116 3.01a6.805 6.805 0 0 0-.097.726c0 .036-.007.066-.015.066a.96.96 0 0 1-.149-.078A4.857 4.857 0 0 0 12 3.03c-.832 0-1.687.243-2.456.698a.958.958 0 0 1-.148.078c-.008 0-.015-.03-.015-.066a6.71 6.71 0 0 0-.097-.725C8.997 1.392 8.337.319 7.46.048a2.096 2.096 0 0 0-.585-.041Zm.293 1.402c.248.197.523.759.682 1.388.03.113.06.244.069.292.007.047.026.152.041.233.067.365.098.76.102 1.24l.002.475-.12.175-.118.178h-.278c-.324 0-.646.041-.954.124l-.238.06c-.033.007-.038-.003-.057-.144a8.438 8.438 0 0 1 .016-2.323c.124-.788.413-1.501.696-1.711.067-.05.079-.049.157.013zm9.825-.012c.17.126.358.46.498.888.28.854.36 2.028.212 3.145-.019.14-.024.151-.057.144l-.238-.06a3.693 3.693 0 0 0-.954-.124h-.278l-.119-.178-.119-.175.002-.474c.004-.669.066-1.19.214-1.772.157-.623.434-1.185.68-1.382.078-.062.09-.063.159-.012z"

const LMSTUDIO_D =
  "M14.025 0c3.492 0 5.237 0 6.571.68a6.24 6.24 0 0 1 2.725 2.724C24 4.738 24 6.484 24 9.975v4.05c0 3.492 0 5.237-.68 6.571a6.24 6.24 0 0 1-2.724 2.725c-1.334.679-3.08.679-6.571.679h-4.05c-3.492 0-5.237 0-6.571-.68A6.24 6.24 0 0 1 .68 20.597C0 19.262 0 17.516 0 14.025v-4.05c0-3.492 0-5.237.68-6.571A6.23 6.23 0 0 1 3.404.68C4.738 0 6.484 0 9.975 0zM7.688 16.313a1.313 1.313 0 0 0 0 2.625h11.625a1.313 1.313 0 0 0 0-2.625zm-3-3.75a1.313 1.313 0 0 0 0 2.624h11.625a1.313 1.313 0 0 0 0-2.624zm3-3.75a1.313 1.313 0 0 0 0 2.624h11.625a1.313 1.313 0 0 0 0-2.624zm-3-3.75a1.313 1.313 0 0 0 0 2.625h11.625a1.313 1.313 0 0 0 0-2.625z"

const GROQ_D =
  "M12.036 2c-3.853-.035-7 3-7.036 6.781-.035 3.782 3.055 6.872 6.908 6.907h2.42v-2.566h-2.292c-2.407.028-4.38-1.866-4.408-4.23-.029-2.362 1.901-4.298 4.308-4.326h.1c2.407 0 4.358 1.915 4.365 4.278v6.305c0 2.342-1.944 4.25-4.323 4.279a4.375 4.375 0 01-3.033-1.252l-1.851 1.818A7 7 0 0012.029 22h.092c3.803-.056 6.858-3.083 6.879-6.816v-6.5C18.907 4.963 15.817 2 12.036 2z"

const CLINE_TOOL_D =
  "m23.365 13.556-1.442-2.895V8.994c0-2.764-2.218-5.002-4.954-5.002h-2.464c.178-.367.276-.779.276-1.213A2.77 2.77 0 0 0 12.018 0a2.77 2.77 0 0 0-2.763 2.779c0 .434.098.846.276 1.213H7.067c-2.736 0-4.954 2.238-4.954 5.002v1.667L.64 13.549c-.149.29-.149.636 0 .927l1.472 2.855v1.667C2.113 21.762 4.33 24 7.067 24h9.902c2.736 0 4.954-2.238 4.954-5.002V17.33l1.44-2.865c.143-.286.143-.622.002-.91m-12.854 2.36a2.27 2.27 0 0 1-2.261 2.273 2.27 2.27 0 0 1-2.261-2.273v-4.042A2.27 2.27 0 0 1 8.249 9.6a2.267 2.267 0 0 1 2.262 2.274zm7.285 0a2.27 2.27 0 0 1-2.26 2.273 2.27 2.27 0 0 1-2.262-2.273v-4.042A2.267 2.267 0 0 1 15.535 9.6a2.267 2.267 0 0 1 2.261 2.274z"

const COPILOT_TOOL_D =
  "M23.922 16.997C23.061 18.492 18.063 22.02 12 22.02 5.937 22.02.939 18.492.078 16.997A.641.641 0 0 1 0 16.741v-2.869a.883.883 0 0 1 .053-.22c.372-.935 1.347-2.292 2.605-2.656.167-.429.414-1.055.644-1.517a10.098 10.098 0 0 1-.052-1.086c0-1.331.282-2.499 1.132-3.368.397-.406.89-.717 1.474-.952C7.255 2.937 9.248 1.98 11.978 1.98c2.731 0 4.767.957 6.166 2.093.584.235 1.077.546 1.474.952.85.869 1.132 2.037 1.132 3.368 0 .368-.014.733-.052 1.086.23.462.477 1.088.644 1.517 1.258.364 2.233 1.721 2.605 2.656a.841.841 0 0 1 .053.22v2.869a.641.641 0 0 1-.078.256Zm-11.75-5.992h-.344a4.359 4.359 0 0 1-.355.508c-.77.947-1.918 1.492-3.508 1.492-1.725 0-2.989-.359-3.782-1.259a2.137 2.137 0 0 1-.085-.104L4 11.746v6.585c1.435.779 4.514 2.179 8 2.179 3.486 0 6.565-1.4 8-2.179v-6.585l-.098-.104s-.033.045-.085.104c-.793.9-2.057 1.259-3.782 1.259-1.59 0-2.738-.545-3.508-1.492a4.359 4.359 0 0 1-.355-.508Zm2.328 3.25c.549 0 1 .451 1 1v2c0 .549-.451 1-1 1-.549 0-1-.451-1-1v-2c0-.549.451-1 1-1Zm-5 0c.549 0 1 .451 1 1v2c0 .549-.451 1-1 1-.549 0-1-.451-1-1v-2c0-.549.451-1 1-1Zm3.313-6.185c.136 1.057.403 1.913.878 2.497.442.544 1.134.938 2.344.938 1.573 0 2.292-.337 2.657-.751.384-.435.558-1.15.558-2.361 0-1.14-.243-1.847-.705-2.319-.477-.488-1.319-.862-2.824-1.025-1.487-.161-2.192.138-2.533.529-.269.307-.437.808-.438 1.578v.021c0 .265.021.562.063.893Zm-1.626 0c.042-.331.063-.628.063-.894v-.02c-.001-.77-.169-1.271-.438-1.578-.341-.391-1.046-.69-2.533-.529-1.505.163-2.347.537-2.824 1.025-.462.472-.705 1.179-.705 2.319 0 1.211.175 1.926.558 2.361.365.414 1.084.751 2.657.751 1.21 0 1.902-.394 2.344-.938.475-.584.742-1.44.878-2.497Z"

const XIAOMI_MIMO_PATHS = [
  "M320 224V352H192V224H320Z",
  "M384 416H128V96H384V416ZM320 160H192V352H320V160Z",
]

type Shape = { paths: string[]; box: [number, number, number, number]; slot: [number, number, number, number]; evenodd?: boolean }

/** 24×24 的官方单色路径统一居中放进 16×16 盒。 */
const VENDOR_BOX: [number, number, number, number] = [0, 0, 24, 24]
const VENDOR_SLOT: [number, number, number, number] = [1, 1, 14, 14]
const vendorShape = (paths: string[], evenodd = false): Shape => ({ paths, box: VENDOR_BOX, slot: VENDOR_SLOT, evenodd })

const SHAPES: Partial<Record<ProviderId, Shape>> = {
  // OpenAI 的结绳标是 Codex 的厂商标识；Claude Code / Gemini 等使用各自的品牌 SVG。
  codex: { paths: [CODEX_D], box: [0, 0, 60.76, 64.08], slot: [0.414825, 0, 15.190125, 16] },
  grok: vendorShape([GROK_D], true),
  ollama: vendorShape([OLLAMA_D]),
  lmstudio: vendorShape([LMSTUDIO_D]),
  groq: vendorShape([GROQ_D], true),
  cline: vendorShape([CLINE_TOOL_D]),
  copilot: vendorShape([COPILOT_TOOL_D]),
  xiaomi: { paths: XIAOMI_MIMO_PATHS, box: [0, 0, 512, 512], slot: [1, 1, 14, 14], evenodd: true },
}

/** 官方彩色 / 渐变 SVG。复杂图形不拆 path，避免再手抄后走样。 */
const IMAGE_SOURCES: Partial<Record<ProviderId, string>> = {
  antigravity: antigravityLogo,
  "baidu-qianfan": baiducloudLogo,
  claude: claudeLogo,
  croli: croliLogo,
  deepseek: deepseekLogo,
  fireworks: fireworksLogo,
  gemini: geminiLogo,
  huaweicloud: huaweicloudLogo,
  kimi: kimiLogo,
  minimax: minimaxLogo,
  modelscope: modelscopeLogo,
  opencode: opencodeLogo,
  openrouter: openrouterLogo,
  qoder: qoderLogo,
  qwen: qwenLogo,
  siliconflow: siliconflowLogo,
  stepfun: stepfunLogo,
  "tencent-cloud": tencentcloudLogo,
  together: togetherLogo,
  trae: traeLogo,
  volcengine: volcengineLogo,
  workbuddy: workbuddyLogo,
  zcode: zcodeLogo,
  pi: piLogo,
}

/** 官方标里仍有深色笔画的，单独给深色主题一份，避免在深色底上消失。 */
const IMAGE_DARK_SOURCES: Partial<Record<ProviderId, string>> = {
  kimi: kimiDarkLogo,
  opencode: opencodeDarkLogo,
}

const COLOR_CLASS: Partial<Record<ProviderId, string>> = {
  codex: "text-logo-codex",
  grok: "text-logo-grok",
  groq: "text-logo-groq",
}

export interface PlatformLogoProps {
  /** 平台 id 或厂商预设 id（deepseek / kimi / …）；未知 id 回落首字母圆标 */
  platform: ProviderId
  /** 默认 16px，与 .pen 中的 C/Logo * 组件一致 */
  size?: number
  className?: string
}

/**
 * 区域版本 id 共用平台的标识（同一产品分国内外两个条目，logo 只有一份）：
 * ZCode 国内版 = ZCode、Qoder CN = Qoder、WorkBuddy AI = WorkBuddy、Trae CN = Trae。
 */
const PLATFORM_ALIASES: Partial<Record<ProviderId, ProviderId>> = {
  "zcode-bigmodel": "zcode",
  "qoder-cn": "qoder",
  "workbuddy-ai": "workbuddy",
  "trae-cn": "trae",
  "minimax-global": "minimax",
  codearts: "huaweicloud",
  "codearts-global": "huaweicloud",
  mimo: "xiaomi",
  dsh: "deepseek",
}

export function PlatformLogo({ platform: rawPlatform, size = 16, className }: PlatformLogoProps) {
  const { t } = useI18n()
  const platform = PLATFORM_ALIASES[rawPlatform] ?? rawPlatform

  const imageSrc = IMAGE_SOURCES[platform]
  if (imageSrc) {
    const darkSrc = IMAGE_DARK_SOURCES[platform]
    if (darkSrc) {
      return (
        <span
          role="img"
          aria-label={platform}
          data-logo={platform}
          data-logo-source="official-svg"
          style={{ width: size, height: size }}
          className={cn("relative inline-block shrink-0", className)}
        >
          <img src={imageSrc} alt="" draggable={false} className="size-full object-contain dark:hidden" />
          <img src={darkSrc} alt="" draggable={false} className="hidden size-full object-contain dark:block" />
        </span>
      )
    }
    return (
      <img
        src={imageSrc}
        width={size}
        height={size}
        alt={platform}
        draggable={false}
        data-logo={platform}
        data-logo-source="official-svg"
        className={cn("shrink-0 object-contain", className)}
      />
    )
  }

  // 自定义供应商：六边形 + 代码标识，不对应任何厂商商标。
  if (platform === "custom") {
    return (
      <span
        role="img"
        aria-label={t("自定义供应商")}
        data-logo="custom"
        data-logo-source="generic"
        style={{ width: size, height: size, borderRadius: size * 0.27 }}
        className={cn("relative grid shrink-0 place-items-center bg-jn-primary-soft text-jn-primary-ink", className)}
      >
        <Hexagon aria-hidden style={{ width: size * 0.8, height: size * 0.8 }} className="absolute" />
        <Code aria-hidden style={{ width: size * 0.5, height: size * 0.5 }} />
      </span>
    )
  }

  const shape = SHAPES[platform]
  const k = size / 16

  // 未登记的平台用首字母圆标，明确不冒充任何品牌图形。
  if (!shape) {
    const letter = platform.charAt(0).toUpperCase()
    return (
      <svg
        width={size}
        height={size}
        viewBox={`0 0 ${size} ${size}`}
        className={cn("shrink-0", className)}
        aria-label={platform}
        role="img"
        data-logo={platform}
        data-logo-source="fallback"
      >
        <circle cx={size / 2} cy={size / 2} r={size / 2} className="fill-surface-3" />
        <text
          x="50%"
          y="54%"
          dominantBaseline="middle"
          textAnchor="middle"
          fontSize={size * 0.5}
          fontWeight="700"
          className="fill-text-secondary"
        >
          {letter}
        </text>
      </svg>
    )
  }

  const renderPath = (
    d: string,
    slot: [number, number, number, number],
    box: [number, number, number, number],
    key: number,
    evenodd?: boolean,
  ) => {
    const [sx, sy, sw, sh] = slot
    const [, , bw, bh] = box
    const scaleX = (sw * k) / bw
    const scaleY = (sh * k) / bh
    return (
      <path
        key={key}
        d={d}
        transform={`translate(${sx * k} ${sy * k}) scale(${scaleX} ${scaleY})`}
        fill="currentColor"
        fillRule={evenodd ? "evenodd" : undefined}
      />
    )
  }

  return (
    <svg
      width={size}
      height={size}
      viewBox={`0 0 ${size} ${size}`}
      className={cn("shrink-0", COLOR_CLASS[platform], className)}
      aria-label={platform}
      role="img"
      data-logo={platform}
      data-logo-source="official-vector"
    >
      {shape.paths.map((d, i) => renderPath(d, shape.slot, shape.box, i, shape.evenodd))}
    </svg>
  )
}
