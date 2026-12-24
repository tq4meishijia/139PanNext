# 139PanNext UI/UX 设计契约（DESIGN.md）

> 版本：v1.0 · 适用方案 C（Tauri 2 + Rust 核心 + Vue 3 Web UI）
> 设计寄存器：**Product / Operate（桌面生产力工具）** · 平台：Windows 10/11 桌面（WebView2）
> 一句话主张：**像 Windows 11 原生文件资源管理器一样熟悉、但比官方客户端更清爽迅捷的 139 云盘工作台。**
> 唯一执行源：本文件。前端颜色、字号、圆角、间距、阴影、组件状态、`data-testid` 一律以本文件为准，不得自行发明值。

---

## 0. 设计铁律与反模板约束

1. **Operate 模式，不是官网**：禁止 Hero、渐变背景、玻璃拟态（`backdrop-filter: blur`）、发光描边、功能三卡片、营销口号、编号小节标签。
2. **主色与渐变**：专业墨蓝 `#2563eb` 为唯一强调色；全站仅允许进度条/纯色平涂，**严禁紫色→粉色渐变**，严禁任何大面积渐变背景。
3. **图标唯一来源 `@lucide/vue`（1.96.0）**：严禁任何 emoji（连面包屑分隔也统一用 Lucide `ChevronRight` 12px 图标，不混用装饰符号）。图标尺寸只允许 **16px**（行内/表格/菜单/按钮内）与 **20px**（独立工具栏图标按钮），描边宽度统一 `1.75`。
4. **字重上限 500**：功能界面只允许 `400`（正文）与 `500`（标题、选中态、表头、按钮）。层级靠字号、字色深浅、底色台阶表达，不用 600/700。
5. **高度与描边二选一**：平面面板/卡片/输入框用 `1px solid var(--border)` 且 `box-shadow: none`；只有真浮层（模态框、右键菜单、下拉、Toast、批量浮动条、拖拽遮罩提示卡）用 `--shadow-*` 且外描边用 `1px solid var(--border-subtle)`（浅深主题均如此），不叠加厚重阴影。
6. **圆角纪律**：只用 `6px`（小控件/标签/菜单项）、`8px`（按钮/输入框/列表选中块/小卡）、`10px`（模态框/抽屉面板/登录卡）。仅进度条轨道、头像色块、状态圆点允许 `9999px` 全圆。
7. **反馈三定律**：Toast 宿主挂在 `App.vue` 根层覆盖层（比任何弹窗/抽屉活得久）；失败时原列表数据保留不清空；Toast 只报「已完成」和「失败」，不报进度（进度只出现在底部传输面板与登录对话框进度区）。

---

## 1. 完整 Design Tokens（可直接写入 `src/styles/tokens.css`）

```css
/* src/styles/tokens.css — 139PanNext Design Tokens (Light default + Dark + Density) */
:root,
[data-theme="light"] {
  color-scheme: light;

  /* A1 品牌与主色 */
  --font-sans: "Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif;
  --font-mono: "Cascadia Mono", "Consolas", "JetBrains Mono", monospace;

  --accent: #2563eb;              /* 实心主按钮底（配白字 5.17:1） */
  --accent-hover: #1d4ed8;        /* 主按钮 hover 底 */
  --accent-active: #1e40af;       /* 主按钮按下底 */
  --accent-ink: #1d4ed8;          /* 文字态链接/选中文字（on accent-soft 5.85:1） */
  --accent-soft: #e8f0fe;         /* 选中背景、次级强调底 */
  --accent-soft-hover: #dcebff;   /* 选中项 hover */
  --on-accent: #ffffff;

  /* 表面层级 */
  --bg: #f5f7fa;                  /* 窗口画布/列表底 */
  --surface: #ffffff;             /* 工具栏、侧栏、表格头、弹窗、卡片 */
  --surface-hover: #f0f3f8;       /* 行/按钮 hover（中性） */
  --surface-active: #e3ebf7;      /* 按下/展开导航底 */
  --surface-inset: #eef2f7;       /* 输入框只读框、进度轨道、面包屑底 */
  --overlay-backdrop: rgba(15, 23, 42, 0.42);

  /* 描边 */
  --border: #d8e0eb;              /* 常规面板/输入框 1px 描边 */
  --border-subtle: #e5eaf2;       /* 表格行分隔、浮层细边 */
  --border-strong: #b7c3d4;       /* 拖拽/强分组边 */

  /* 文字（全部 ≥4.5:1） */
  --ink: #1a2333;                 /* 主文字（on bg 14.4 / on surface 15.1） */
  --ink-secondary: #3f4c5e;       /* 次主文字（on surface 8.4） */
  --muted: #5b6779;               /* 辅助文字（on bg 5.34 / on surface 5.74） */
  --placeholder: #5b6779;         /* 占位符同 muted，禁止更浅 */
  --on-danger: #ffffff;

  /* 语义四件套（背景 + 深文字，对比度均 ≥4.79:1） */
  --info-bg: #e8f0fe;     --info-ink: #1d4ed8;      /* 5.85 */
  --success-bg: #f0fdf4;  --success-ink: #15803d;   /* 4.79 */
  --warning-bg: #fffbeb;  --warning-ink: #b45309;   /* 4.84 */
  --danger-bg: #fef2f2;   --danger-ink: #b91c1c;    /* 5.91 */
  --danger: #dc2626;      /* 危险实心按钮底（白字 4.83:1） */
  --danger-hover: #b91c1c;
  --success: #15803d;     /* 状态点/进度完成 */
  --warning: #b45309;     /* 状态点/警示图标（文字用 --warning-ink） */

  /* 文件类型图标固有色（非文字，仅 16px 图标着色） */
  --icon-folder: #d97706;
  --icon-folder-fill: #fbbf24;
  --icon-image: #059669;
  --icon-video: #2563eb;
  --icon-audio: #7c3aed;  /* 纯色小图标允许，禁渐变 */
  --icon-archive: #b45309;
  --icon-doc: #2563eb;
  --icon-sheet: #15803d;
  --icon-generic: #64748b;

  /* 阴影（仅浮层使用） */
  --shadow-sm: 0 2px 8px rgba(15, 23, 42, 0.08);
  --shadow-md: 0 8px 24px rgba(15, 23, 42, 0.12), 0 2px 6px rgba(15, 23, 42, 0.06);
  --shadow-lg: 0 20px 48px rgba(15, 23, 42, 0.18), 0 4px 12px rgba(15, 23, 42, 0.08);

  /* 焦点环 */
  --focus-ring: 0 0 0 2px var(--surface), 0 0 0 4px #2563eb;
}

[data-theme="dark"] {
  color-scheme: dark;

  --accent: #2563eb;              /* 实心按钮保持 #2563eb 以保证白字 5.17:1 */
  --accent-hover: #3b82f6;
  --accent-active: #1d4ed8;
  --accent-ink: #60a5fa;          /* 深色下文字态主色（on surface 6.71:1） */
  --accent-soft: #1b2f52;         /* 选中底（配 --accent-ink 5.24:1） */
  --accent-soft-hover: #223c68;
  --on-accent: #ffffff;

  --bg: #0f131a;
  --surface: #171c26;
  --surface-hover: #1f2633;
  --surface-active: #263042;
  --surface-inset: #121721;
  --overlay-backdrop: rgba(3, 7, 18, 0.62);

  --border: #2c3647;
  --border-subtle: #232c3a;
  --border-strong: #43516a;

  --ink: #eef2f8;                 /* on surface 15.19 */
  --ink-secondary: #c2cad6;       /* on surface 10.33 */
  --muted: #94a3b8;               /* on surface 6.66 / on bg 7.26 */
  --placeholder: #94a3b8;

  --info-bg: #172a4d;     --info-ink: #60a5fa;      /* 5.60 */
  --success-bg: #14291f;  --success-ink: #4ade80;   /* 8.90 */
  --warning-bg: #2b2416;  --warning-ink: #fbbf24;   /* 9.20 */
  --danger-bg: #2b1a1e;   --danger-ink: #f87171;    /* 5.98 */
  --danger: #dc2626;
  --danger-hover: #ef4444;
  --success: #4ade80;
  --warning: #fbbf24;

  --icon-folder: #fbbf24;
  --icon-folder-fill: #f59e0b;
  --icon-image: #34d399;
  --icon-video: #60a5fa;
  --icon-audio: #a78bfa;
  --icon-archive: #fbbf24;
  --icon-doc: #60a5fa;
  --icon-sheet: #4ade80;
  --icon-generic: #94a3b8;

  --shadow-sm: 0 2px 8px rgba(0, 0, 0, 0.32);
  --shadow-md: 0 8px 24px rgba(0, 0, 0, 0.42), 0 2px 6px rgba(0, 0, 0, 0.28);
  --shadow-lg: 0 20px 48px rgba(0, 0, 0, 0.55), 0 4px 12px rgba(0, 0, 0, 0.35);

  --focus-ring: 0 0 0 2px var(--surface), 0 0 0 4px #60a5fa;
}

:root {
  /* A2 结构层：间距（4 的倍数） */
  --space-1: 4px;
  --space-2: 8px;
  --space-3: 12px;
  --space-4: 16px;
  --space-5: 20px;
  --space-6: 24px;
  --space-8: 32px;
  --space-10: 40px;
  --space-12: 48px;

  /* 圆角 */
  --radius-sm: 6px;
  --radius-md: 8px;
  --radius-lg: 10px;
  --radius-full: 9999px;

  /* 字号（全站仅 5 档，平行内容共用一档） */
  --text-xs: 12px;   /* 辅助说明、表头、徽章、状态栏 */
  --text-sm: 13px;   /* 文件列表行、菜单项、表单正文（Operate 基准尺） */
  --text-md: 14px;   /* 输入框正文、对话框正文、按钮主文案 */
  --text-lg: 16px;   /* 区块标题、面包屑当前页、工具栏标题 */
  --text-xl: 20px;   /* 登录对话框标题 / 空状态主标题 */

  --leading-ui: 1.4;
  --leading-body: 1.55;

  /* 布局常量 */
  --toolbar-h: 56px;
  --workbar-h: 48px;
  --statusbar-h: 28px;
  --transfer-summary-h: 36px;
  --transfer-panel-h: 320px;
  --sidebar-w: 232px;
  --sidebar-collapsed-w: 60px;

  /* 密度（默认舒适 36px，可在紧凑 32px 与宽松 40px 间切换） */
  --row-h: 36px;
  --cell-pad-y: 6px;

  /* 动效 */
  --dur-fast: 100ms;
  --dur-base: 150ms;
  --dur-modal: 200ms;
  --ease-out: cubic-bezier(0.2, 0, 0, 1);

  /* z-index 固定七层 */
  --z-base: 0;
  --z-sticky: 10;       /* 表头吸顶、批量浮动条 */
  --z-dropdown: 40;     /* 下拉、上下文菜单、tooltip */
  --z-drawer: 50;       /* 展开传输面板 */
  --z-modal-backdrop: 80;
  --z-modal: 90;
  --z-toast: 120;       /* Toast 永远在最上 */
  --z-drag-overlay: 130;
}

[data-density="compact"] {
  --row-h: 32px;
  --cell-pad-y: 4px;
}
[data-density="comfortable"] {
  --row-h: 36px;
  --cell-pad-y: 6px;
}
[data-density="relaxed"] {
  --row-h: 40px;
  --cell-pad-y: 8px;
}

/* 全局基础与无障碍 */
*, *::before, *::after { box-sizing: border-box; }
html, body, #app { height: 100%; margin: 0; }
body {
  font-family: var(--font-sans);
  font-size: var(--text-sm);
  line-height: var(--leading-ui);
  color: var(--ink);
  background: var(--bg);
  overflow: hidden;                 /* 桌面工作台由内部区域滚动，禁止整窗滚动 */
  -webkit-font-smoothing: antialiased;
  user-select: none;                /* 文件管理器默认不刷蓝文本；输入框/URL 框例外 */
}
input, textarea, .selectable-text { user-select: text; }
button, input, select { font: inherit; color: inherit; }
.num, td.col-size, td.col-time, .transfer-speed {
  font-variant-numeric: tabular-nums;  /* 大小/时间/速度数字等宽对齐不跳动 */
}
:focus { outline: none; }
:focus-visible {
  outline: none;
  box-shadow: var(--focus-ring);
  border-radius: var(--radius-sm);
}
@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after {
    animation-duration: 0.01ms !important;
    transition-duration: 0.01ms !important;
    scroll-behavior: auto !important;
  }
}
/* 统一细滚动条，内缩不贴边 */
::-webkit-scrollbar { width: 10px; height: 10px; }
::-webkit-scrollbar-thumb {
  background: var(--border-strong);
  border: 3px solid transparent;
  background-clip: padding-box;
  border-radius: var(--radius-full);
}
::-webkit-scrollbar-thumb:hover { background: var(--muted); border: 2px solid transparent; background-clip: padding-box; }
::-webkit-scrollbar-track { background: transparent; }
```

**对比度对账（实测值）**：

| 组合 | 浅色 | 深色 |
|---|---|---|
| `--ink` on `--surface` | 15.1:1 | 15.19:1 |
| `--ink-secondary` on `--surface` | 8.4:1 | 10.33:1 |
| `--muted` on `--bg` / `--surface` | 5.34 / 5.74:1 | 7.26 / 6.66:1 |
| `--accent-ink` on `--accent-soft` | 5.85:1 | 5.24:1 |
| 白字 on `--accent` 主按钮 | 5.17:1 | 5.17:1 |
| 白字 on `--danger` 危险按钮 | 4.83:1 | 4.83:1 |

主题切换：`localStorage["139pannext.theme"]` 存 `"system" | "light" | "dark"`（默认 `"system"`）。`ui` store 监听 `window.matchMedia('(prefers-color-scheme: dark)')` 并设置根节点 `document.documentElement.dataset.theme`；工具栏主题按钮循环三档并附文字菜单（「跟随系统 / 浅色 / 深色」），图标依次为 `Monitor` / `Sun` / `Moon`。密度同理存 `localStorage["139pannext.density"]`（默认 `"comfortable"`）。

---

## 2. 整体空间布局（ASCII 线框 + 精确尺寸）

### 2.1 基准窗口 1280×820（展开态）

```
+----------------------------------------------------------------------------------+
| 顶部工具栏 TopToolbar  h=56px  bg=--surface  下 1px --border-subtle  px=16px      |
| [Cloud图标20] 139PanNext | [个人云新版▾ 180px] | [Search图标 搜索当前目录… flex:max 320] |
|                                [新建文件夹] [上传▾] [列表|网格] [密度] [主题] [● 138****1234] |
+------------------+---------------------------------------------------------------+
| 左侧边栏 Sidebar | 主工作区 MainWorkspace  flex:1  min-width:0  bg=--bg            |
| w=232px          | +-------------------------------------------------------------+ |
| bg=--surface     | | 工作栏 WorkBar h=48px px=16px                                | |
| 右1px --border   | | [←][→][↑] 根目录 › 工作 › 2026  [复制路径图标]   [视图内操作区]| |
|                  | +-------------------------------------------------------------+ |
| 我的文件 (active)| | 批量操作浮动条（选中≥1时浮于列表顶部居中，不挤动布局）           | |
| 下载管理    [2]  | | 名称↑ | 大小 | 修改时间 | 操作       表头 h=36px sticky       | |
| 上传任务    [1]  | | [x][Folder图标] 设计资料…      —    2026-12-24  操作图标      | |
| 分享链接         | | [ ][File图标]   季度总结报告.pdf  2.4 MB …                     | |
|                  | |  行高 var(--row-h)=36px（紧凑32/宽松40），可滚动               | |
| 目录树 h=auto    | |  点侧栏「下载管理」/「上传任务」时，主工作区整体切换为对应管理页  | |
| flex:1 滚动      | |  （详见 §2.3 下载管理页与 §2.4 上传任务页），左侧目录树保持可用  | |
|  ▾ 根目录        | |  便于从目录树/文件列表添加云盘文件到下载                         | |
|    ▸ 工作        | |                                                             | |
|    ▸ 照片        | |                                                             | |
|                  | |                                                             | |
|                  | +-------------------------------------------------------------+ |
| +--------------+ | | 传输汇总栏 TransferBar（常驻） h=36px bg=--surface 上1px边     | |
| | 容量卡片     | | | [↑↓图标] 上传 2 · 下载 1 · 3.2 MB/s          [限速][Settings图标][展开图标]| |
| | 已用42.6/2TB | | +-------------------------------------------------------------+ |
| | [====----]   | | 状态栏 StatusBar h=28px px=12px fs=12px bg=--surface          | |
| | 剩余 1.96 TB | | 共 128 项 · 已选 3 项 | 节点 personal · baidu/139 host | 已登录 · v0.1.0 |
| | [Shield]DPAPI| |                                                             |
| +--------------+ |
+------------------+
```

> 线框中括号内的文字仅作位置示意，代码里**一律使用对应 Lucide 组件**（Cloud / Search / Folder / FileText / Download / Pencil / MoreHorizontal / ShieldCheck / ArrowUp / Settings2 / ChevronUp 等）。

### 2.2 各区域精确规格

#### A. 顶部工具栏 `TopToolbar`（56px，左右内边距 16px，元素间距 8px）

从左到右顺序（不可随意换序）：

1. **品牌区**：Lucide `Cloud` 20px（`--accent` 色）+ 文字「139PanNext」`--text-lg` 16px / 字重 500，与后侧分隔留白 16px。不做人造 Logo 复杂插画。
2. **存储域下拉 `StorageDomainSelect`**：宽 176px、高 32px、圆角 6px、1px `--border`、`--surface` 底。选项：
   - 个人云新版（`personal_new`，默认）
   - 个人云旧版（`personal`）
   - 家庭云（`family`）
   - 共享群（`group`）
   - 分享链接（`share`）——选中它时主区立即切换到「分享链接工作台」（见 C 节），域名下拉仍保留便于切回。
   - 当域为 `family` / `group` 且需要指定 `cloudID` 时，下拉右侧紧贴出现 148px 宽的 `cloudID` 参数输入框（placeholder「cloudID（家庭/共享群）」，`title="当前存储域的 cloudID，可留空使用默认"`）；有多个可用 cloudID 时改为下拉选择。切换存储域重置当前路径为根目录并重新拉取列表。
3. **搜索框**：左侧 `Search` 16px 图标，宽自适应（最大 320px，最小 160px，弹性 `flex: 0 1 320px`），高 32px，placeholder「搜索当前目录…」。仅过滤当前已加载目录（前端即时过滤，大小写不敏感；若后端提供全盘搜索接口则切换为回车触发全盘搜索并在面包屑提示「搜索：关键词 ×」）。右侧有内容时显示 `X` 16px 清空按钮（点击清空并聚焦输入框）。快捷键 `Ctrl+F` 聚焦搜索框。
4. **弹性空白** `flex: 1`（把右侧操作推至右端）。
5. **主操作组**：
   - 「新建文件夹」按钮：高 32px、`FolderPlus` 16px + 文案，次按钮样式（`--surface` 底 + 1px `--border`，hover `--surface-hover`）。**仅 `personal_new` 域可用**：当 `domain !== 'personal_new'`（含 personal/family/group/share）时禁用，`title="新建文件夹目前仅支持个人云新版，当前存储域为只读"`；若兜底误触后端返回 `ERR_UNSUPPORTED:`，用 `parseIpcError` 提取中文消息 Toast。
   - 「上传」主按钮（唯一实心蓝）：高 32px、`--accent` 底白字、`Upload` 16px + 「上传」+ 右侧小箭头 `ChevronDown`（下拉菜单：「上传文件」「上传文件夹」）。快捷键 `Ctrl+U`。**同样仅 `personal_new` 域可用**，其它域按钮禁用且 `title="上传目前仅支持个人云新版，当前存储域为只读"`。
6. **视图与偏好图标按钮组**（每个 32×32px，图标 20px，`title` 必填）：
   - 视图切换分段控件（列表 `List` / 网格 `LayoutGrid`），当前项底 `--accent-soft`、图标色 `--accent-ink`。
   - 密度切换按钮（`Rows3` 图标，`title="列表密度：当前舒适"`，点击弹出小菜单：紧凑 32 / 舒适 36 / 宽松 40）。
   - 主题切换按钮（`Monitor`/`Sun`/`Moon` 图标，`title="主题：跟随系统（点击切换）"`，点击弹出菜单三档单选）。
   - **全局设置入口按钮**（`Settings` 20px 图标，`data-testid="settings-entry-btn"`，`aria-label="设置"`，`title="下载与传输设置"`）：点击打开「下载与传输设置」模态框（见 §2.5）。
   - 侧栏折叠开关放在侧栏顶部或品牌区右侧：`PanelLeft` 20px，`title="收起/展开侧边栏 (Ctrl+B)"`，快捷键 `Ctrl+B`。

#### B. 左侧边栏 `Sidebar`（展开 232px / 收起 60px，过渡仅宽度 `150ms var(--ease-out)`，reduced-motion 下瞬切）

- **顶部主导航组**（4 个固定一级入口，padding 8px，每项高 36px，圆角 6px，左右内边距 10px，图标 16px + 文字 13px）：
  1. `HardDrive` 「我的文件」（`data-testid="nav-files"`）——主工作区显示云盘文件浏览器。激活态：底 `--accent-soft`、字色 `--accent-ink`、字重 500；非激活 `--ink-secondary`。
  2. `ArrowDownToLine` 「下载管理」（`data-testid="nav-downloads"`）+ **活动下载数角标**（排队中+下载中任务数，`--accent-soft` 底 + `--accent-ink` 字，12px，最小宽 20px 全圆；0 时不显示）。点击主工作区切换为独立的**下载管理页面**（§2.5），不是弹抽屉。
  3. `ArrowUpFromLine` 「上传任务」（`data-testid="nav-uploads"`）+ **活动上传数角标**（规则同下载）——点击主工作区切换为「上传任务」管理视图（§2.6），与下载管理完全分开，绝不混在同一页签里。
  4. `Link2` 「分享链接」（`data-testid="nav-shares"`）——打开分享链接访问页（并在非默认域分享态下可用）。点击后底部传输汇总栏仍常驻，方便切回云盘时看到后台下载进度。
- **目录树 `DirectoryTree`**（占据剩余高度，`overflow-y: auto`，padding 4px 8px，顶部 1px `--border-subtle` 分隔 + 12px 小标题「目录」`--muted`）：
  - 懒加载：父节点未展开过则展开时才请求子文件夹；展开中显示右侧 12px `LoaderCircle` 旋转（`prefers-reduced-motion` 下换为静态「…」文本），展开失败在该节点下方显示一行 12px 红字「加载失败，点击重试」（可点击重试，不弹 Toast 刷屏）。
  - 节点行高 30px，每层缩进 14px；左侧 `ChevronRight`（展开旋转 90°，`transition: transform 150ms`）+ `Folder`/`FolderOpen` 16px（`--icon-folder`）+ 名称单行省略。
  - 当前路径节点高亮 `--accent-soft` 底 + `--accent-ink` 文字；非当前但属于当前路径祖先的节点文字 `--ink` 字重 500。目录树与主区面包屑双向同步。
  - 收起态（60px）：保留四个主导航 40×40px 图标按钮（居中，带 `title` tooltip，活动角标缩为右上角 6px 小圆点 `--accent`）+ 展开按钮；隐藏目录树、文字与容量卡片详情，底部容量只显示一个容量小图标（`title="容量：已用 42.6 GB / 2 TB"`，点击展开侧栏）。
- **底部容量卡片**（贴底，margin 12px，padding 12px，圆角 8px，`--bg` 底 + 1px `--border-subtle`，不用大阴影）：
  - 第一行「云盘空间」13px/500 + 右侧百分比 `42%`（`tabular-nums`）。
  - 进度条：高 6px、全圆角、轨道 `--surface-inset`、填充 `--accent`（使用率 >90% 改 `--warning`，>98% 改 `--danger`）。
  - 文字：「已用 42.6 GB / 100 GB」（12px `--ink-secondary`），下一行「剩余 57.4 GB」（12px `--muted`）。未登录/未拉取到时显示「登录后查看容量」。
  - 底部安全标识：Lucide `ShieldCheck` 14px（`--success` 色）+ 12px 文字「DPAPI 凭据加密」（`--ink-secondary`，`title="登录凭据经 Windows DPAPI 加密保存在本机 %APPDATA%\\139PanNext，不上传第三方"`）。

#### C. 主工作区 `MainWorkspace`（flex 列布局，`min-width:0; min-height:0`）

**C1. 工作栏（48px，px 16px，gap 8px，底 `--bg` 或 `--surface` 与列表融为一体）**
- 左侧历史导航三按钮（各 28×28px）：`ArrowLeft` 后退、`ArrowRight` 前进、`ArrowUp` 返回上级（根目录禁用，opacity 0.45）。对应快捷键：后退 `Alt+←`、返回上级 `Backspace`。
- 面包屑 `BreadcrumbBar`（`data-testid="breadcrumb"`，flex:1，高 32px，可横向滚动不折行）：
  - 形如「根目录 › 工作 › 2026」，分隔用 Lucide `ChevronRight` 12px `--muted`。
  - 非末级项为按钮样式（hover 出现 `--surface-hover` 圆角 6px 底，字色 `--ink-secondary` hover `--accent-ink`）；末级当前目录字色 `--ink` 字重 500 不可点。
  - 层级 >6 时中间折叠为「…」下拉按钮（点击列出被折叠祖先路径）。
  - 右侧贴边「复制当前路径」图标按钮（`Copy` 16px，`title="复制当前路径"`），点击后 Toast「已复制路径」。
- **分享链接模式专属条**（当域为 `share` 或点侧栏「分享链接」进入访问态时，替换或叠加在工作栏下方 48px 高的独立行内，不弹窗）：
  - 链接图标 `Link2` 16px + 输入框（`data-testid="share-link-input"`，flex:1，placeholder「粘贴分享链接，或输入 link_id / link_id#提取码」，支持粘贴完整 `https://yun.139.com/...` URL 自动解析 link_id 与密码）+ 主按钮「打开分享」（`data-testid="share-link-open"`）。
  - 若分享需要提取码，输入框右侧就地展开「提取码」输入框（宽 120px，4–8 位，自动聚焦），错误时输入框边框变 `--danger` 并在下方就地红字提示（不撑破行高：用绝对定位浮签或在预留 28px 错误行区域显示，优先浮于输入框下方的 `shadow-sm` 小提示卡）。
- 右侧（非分享模式显示，或并入工具栏，避免与 TopToolbar 重复）：工作栏右侧只放「刷新」（`RefreshCw` 16px，`title="刷新当前目录 (F5)"`）、「上传」（可只放 TopToolbar，工作栏右侧保持留白干净）。**新建文件夹与上传主入口固定在 TopToolbar**，工作栏右侧仅保留 `RefreshCw` 刷新 + 当前过滤结果计数（搜索时有值才显示「筛选出 N 项」）。

**C2. 批量操作浮动条 `BatchActionBar`（选中 ≥1 项时挂载）**
- 位置：主工作区顶部居中、浮于文件列表上方（`position: absolute; top: 8px; left: 50%; transform: translateX(-50%); z-index: var(--z-sticky)`），不挤压文件行。
- 样式：高 40px，padding 0 12px，圆角 8px，`--surface` 底，`1px solid var(--border)` + `--shadow-md`。
- 内容：左侧 checkbox（全选/半选态）+「已选 **N** 项」（N 用 `tabular-nums`）｜分隔细线｜按钮（高 28px，图标 16px + 13px 文案）：「下载」(`Download`)、「移动」(`FolderInput`)、「复制」(`Copy`)、「删除」（红字 `--danger-ink`，图标 `Trash2`）｜「取消选择」（ghost 按钮，`Esc` 快捷键同效）。
- 非 `personal_new` 只读域下仅显示「下载」与「取消选择」（移动/复制/删除写操作均隐藏或禁用并给只读 tooltip）。

**C3. 文件列表视图（默认）`FileTable`**
- 列定义（table 固定布局 `table-layout: fixed`，表头高 36px 吸顶 `--sticky`，`--surface` 底，12px 字重 500 `--muted`，底部 1px `--border-subtle`）：

| 列 | 宽度规则 | 对齐 | 内容与排序 |
|---|---|---|---|
| 复选框 | 36px 固定 | 居中 | 表头全选 checkbox（支持半选 `indeterminate`）；行 checkbox 默认 opacity 0.65、hover/选中行变 1（键盘聚焦行也可见） |
| 名称 | 弹性 `auto`，最小 220px | 左 | 图标 16px + 文件名；点击表头「名称」切换 名称升序(A→Z) → 降序(Z→A)，文件夹始终排在文件前（可在设置关闭） |
| 大小 | 120px 固定（<1080px 缩至 104px） | 右（右内边距 16px） | 文件夹显示 `—`（`--muted`）；文件显示 `fmtSize`（如 `2.4 MB`），`tabular-nums`；支持按字节排序 |
| 修改时间 | 168px 固定（<1080px 隐藏或缩为 140px） | 左 | `YYYY-MM-DD HH:mm`（`tabular-nums`，完整秒级放 `title`）；支持时间升降序 |
| 操作 | 116px 固定 | 右（右内边距 12px） | 行内快捷图标按钮（20px 图标，28×28 点击区，见下） |

- 排序指示：当前排序列显示 `ArrowUp` / `ArrowDown` 12px `--accent-ink`，其余列表头 hover 才淡显 `ArrowUpDown`（不干扰阅读）。
- **数据字段对齐（`FileItem` / `list_dir`）**：列表项字段为 `item.isDir`（非 `is_dir`）、`item.size`、`item.updated || item.created`、`item.thumb`、`item.path`；`list_dir({ path, folderId, domain, cloudId, linkId })` 返回 `ListDirResult { path, folderId, domain, items, quota }`（下钻子目录回传 `folderId` 更稳）。网格缩略图仅在 `item.thumb` 非空时 `<img :src="item.thumb" loading="lazy">`，加载失败或空值回退类型图标。分享链接浏览用 `share_list({ linkId, password, nodeId })`（返回 `FileItem[]`，目录项 `id` 为 `linkId|password|caId` 复合串，下钻传该 id 或末段 `caId` 作 `nodeId`），分享文件下载用 `share_download_url({ linkId, password, coId })` 返回的完整 URL string；分享接口需登录态，未登录时分享区显示登录引导。
- **图标与文件类型映射（全部 Lucide，禁止 emoji）**：
  - 文件夹：`Folder`（闭合）/ 展开态目录树 `FolderOpen`，颜色 `--icon-folder`，可用浅填充 `--icon-folder-fill`。
  - 图片（`.jpg .jpeg .png .gif .webp .bmp .heic`）：网格视图优先显示懒加载缩略图（`<img loading="lazy" decoding="async">`，列表视图可在宽度足够或设置开启时显示 20×20 缩略小图，默认用 `FileImage` 图标 `--icon-image` 保证滚动性能）。
  - 视频 `FileVideo`（`--icon-video`）、音频 `FileMusic`（`--icon-audio`）、压缩包 `FileArchive`（`--icon-archive`）、文档 `.pdf .doc .docx .txt .md` `FileText`（`--icon-doc`）、表格 `.xls .xlsx .csv` `FileSpreadsheet`（`--icon-sheet`）、其他 `File`（`--icon-generic`）。
- **长文件名处理**：名称单元格 `min-width: 0`；内部名称 span `overflow: hidden; white-space: nowrap`。默认使用**中间省略保留扩展名**（如 `2026年度工作总结汇报_最终修订版…（第12稿）.docx` → `2026年度工作总结汇…第12稿.docx`）：实现方式为一个 flex 容器，前段 span `overflow:hidden; text-overflow:ellipsis` 弹性收缩，后段（最后 8–12 个字符含扩展名）`flex-shrink: 0`；整格 `title` 与 hover tooltip 显示完整文件名，确保不撑破列宽。
- **行状态**：
  - Default：`--bg` 或 `--surface` 平涂（推荐表格整体 `--surface` 面板或 `--bg` 无边框画布 + 行间 `1px --border-subtle` 细线，推荐 `--surface` 面板使选中色更干净；本契约定为：列表容器铺满主区、行底透明于 `--bg`，行底边 `1px --border-subtle`）。
  - Hover：`--surface-hover`，同时右侧「操作」列快捷按钮显现（平时隐藏但保留占位宽度，避免布局跳动；键盘 Tab 聚焦到按钮时同样强制显现）。
  - Selected（单击选中或 Ctrl/Shift 多选）：整行底 `--accent-soft`，名称字色 `--ink` 不变，左侧不画粗色条（遵守禁侧条纹铁律）。多选范围：`Shift+Click` 或 `Shift+↑↓`。
  - 双击文件夹：进入文件夹；单击文件夹名称或图标：选中（与 Windows 资源管理器一致）。Enter 打开文件夹或触发文件下载/预览（本客户端无内置预览器，文件 Enter 行为 = 下载并 Toast 提示已加入下载队列，避免假装能预览）。

**行内 hover 快捷操作（操作列）**
- 非文件夹文件：`Download`（下载）、`Link2`（复制/查看直链）、`MoreHorizontal`（更多）。
- 文件夹：`FolderOpen`（打开）、`MoreHorizontal`（更多）。
- 每个按钮必须有 `aria-label` 与 `title`（如「下载 xxx.zip」）。

**右键上下文菜单 `ContextMenu`**（portal 到 body，`role="menu"`，宽 208px，圆角 8px，`--surface` 底 + 1px `--border` + `--shadow-md`，菜单项高 32px、圆角 6px、左右 12px、图标 16px + 文字 13px）：
- 文件夹打开时菜单项：「打开」（`FolderOpen`，Enter/双击默认项加粗 500）→ 分隔线 →「下载」（文件夹打包下载若不支持则置灰并注明「文件夹请进入后下载」）→ 复制下载直链（文件夹置灰）→「重命名 (F2)」→「移动到…」→「复制到…」→ 分隔线 →「移入回收站」（`Trash2`，字与图标用 `--danger-ink`，hover 底 `--danger-bg`）。
- 多选时菜单顶部显示「已选 N 项」不可点小标题，菜单项变为「下载（N 项）」「移动到…」「复制到…」「移入回收站（N 项）」，重命名在多选时隐藏或禁用（避免歧义，本契约禁用并注明「请单选后重命名」）。
- 空白处右键：「新建文件夹」「上传文件」「刷新」「全选」「视图切换：列表/网格」。**非 `personal_new` 域下所有写菜单项一律 `disabled: true` 并附 tooltip「当前存储域仅支持浏览与下载」**（后端兜底返回 `ERR_UNSUPPORTED:`，按 §8 解析中文展示）。F2 重命名与 `Delete` 快捷键在非 `personal_new` 域同样不进入编辑/确认，而是 Toast 提示「当前存储域仅支持浏览与下载」。
- 浮层安全：菜单打开时计算 `window.innerWidth/innerHeight`，右侧不足 216px 则向左翻（以鼠标点为右缘），下方不足菜单高度则向上翻；两侧均放不下时钳制在 `8px` 视口内边距内并允许菜单内部滚动。绝不来回振荡。点击外部或 Esc 关闭，焦点返回触发右键的行。

**C4. 网格视图 `FileGrid`**
- 内边距 16px，`display: grid; grid-template-columns: repeat(auto-fill, minmax(148px, 1fr)); gap: 12px`；<1080px 时 `minmax(124px, 1fr)`。
- 卡片：padding 12px 8px 10px，圆角 8px，边框 `1px solid transparent`（不画死边框，hover 时 `--surface` 底 + `1px --border-subtle`）。
- 缩略图区：高 88px 居中，圆角 6px，背景 `--surface-inset`；图片类型显示懒加载缩略图（`object-fit: cover`，加载失败回退大图标 40px `FileImage`），其他类型显示 40px 类型彩色 Lucide 图标。左上角悬浮 checkbox（hover 或选中时显示）。
- 名称：13px 居中或左对齐（推荐居中像 Windows 网格，但左对齐更整齐——本契约定为**左对齐**方便扫读），固定两行高度（`line-height: 1.35; min-height: 35px; display: -webkit-box; -webkit-line-clamp: 2`），超出省略，`title` 全名。名称下方一行 12px `--muted`：文件夹「—」或文件大小。
- 选中态：`background: var(--accent-soft); border-color: var(--accent)`（2px 视觉用 `box-shadow: inset 0 0 0 1px var(--accent)` 实现以免抖动，外描边保持 1px `--accent`）。

#### D. 传输任务面板 `TransferDrawer`（底部锚定，非模态，不遮挡弹窗）

- **常驻汇总栏**（高 36px，宽 = 主工作区宽，即位于左侧边栏右侧底部，`--surface` 底，上边 `1px --border`）：
  - 左侧图标 `ArrowLeftRight` 16px + 摘要文字：「上传 2 · 下载 1」+ 右侧「↓ 2.4 MB/s · ↑ 512 KB/s」（`tabular-nums`，12px `--ink-secondary`）。全部空闲时显示「传输队列为空」或「暂无进行中的传输」。
  - 右侧快捷入口：「并发/限速」小按钮（`Gauge` 或 `Settings2` 16px + 12px 文字「设置」，点击弹出 240px 小浮层：同时上传数 `[1-8]`、同时下载数 `[1-8]`、下载限速下拉「不限 / 1 MB/s / 2 MB/s / 5 MB/s / 自定义」、上传限速同）+ 「清除已完成」文字按钮（12px，有已完成任务时可用）+ 展开/收起按钮（`ChevronUp` / `ChevronDown` 16px，`title="展开/收起传输列表"`）。
- **展开态**：点击汇总栏主体（按钮/输入控件除外）或 `Ctrl+J` 切换展开。展开面板高 **320px**（固定，包含汇总栏；即任务列表区净高 `320 - 36 = 284px`，内部滚动；不遮挡模态框，打开模态框时抽屉保持原状但在 z 轴下层）。窄窗口（高度 <680px）时抽屉高度降为 `min(320px, 45vh)`。
- 展开列表每行高 44px，列：类型图标（上传 `ArrowUpFromLine` / 下载 `ArrowDownToLine`，16px `--accent-ink`）｜文件名（单行省略，`title` 全路径，宽度 flex 2）｜进度条（flex 2，高 6px；状态着色：进行中 `--accent`、已完成 `--success`、失败 `--danger`、暂停 `--warning`）｜百分比与已传字节（固定 168px，12px `tabular-nums`，如 `64% · 128.4/200 MB`）｜实时速度（固定 96px，12px `tabular-nums`，仅进行中显示如 `3.2 MB/s`）｜状态徽章（固定 64px，圆角 6px 背景语义色 `--info-bg` 等 + 文字 `--info-ink` 等 12px：「等待中/传输中/已暂停/已完成/失败/已取消」）｜操作按钮（固定 112px：暂停/继续 `Pause`/`Play`、失败时重试 `RotateCw`、取消 `X`；已完成行只显示「移除记录」`X`）。
- 底部抽屉定位是**全局快速监控**（任何页面都能瞥见速度并暂停任务）；点击汇总栏的「查看全部下载」链接（`data-testid="go-download-manager"`，12px `--accent-ink`）直接跳到「下载管理」独立页面。抽屉内的「设置」按钮不再自弹一套并发输入框，统一打开全局唯一的「下载与传输设置」模态框（§2.5），避免两处数值不一致。

#### E. 状态栏 `StatusBar`（底部 28px，padding 0 12px，12px `--muted`，`--surface` 底，上边 `1px --border-subtle`，gap 16px）

- 左：「共 128 项」（搜索过滤时「显示 12 / 共 128 项」）+（选中 >0 时）「已选 3 项」。
- 中左：存储域类型标签（如「个人云新版」）+ 当前 API 主机简写（如 `host: caiyun.feixin.10086.cn` 缩写显示域名主段，完整值放 `title`）。
- 右：登录状态点（6px 圆点：已登录 `--success`、未登录/过期 `--muted`、登录异常 `--danger`）+ 文字「已登录 138****1234」或「未登录」（点击打开登录对话框）+ 分隔竖线 + 「v0.1.0」（版本号取自 `invoke("app_version")`，失败回退 package.json 版本）。

#### 下载与上传数据流统一约定（前端必读）
- **下载全部由后端内建 aria2 引擎执行**（云盘文件下载先换取预签名直链再交 aria2；直链 URL 任务直接交 aria2）。因此「下载管理页」与底部抽屉里的下载行共享同一份 `downloads` 任务源（任务以 aria2 `gid` 为唯一标识），不要前端各维护一份造成状态分裂。
- 「上传任务」走 Rust 上传核心，归 `uploads` 任务源；底部抽屉是两者的只读/快捷操作镜像，主区「下载管理」与「上传任务」是两个互不混杂的独立页面。

### 2.3 下载管理页面（独立主区页面 `DownloadManagerView`）

当侧栏选中「下载管理」时，主工作区不再渲染文件面包屑与文件表格，整体渲染本页面；左侧目录树与容量卡照常显示（方便去「我的文件」勾选文件后点「添加云盘文件」）。

#### ASCII 线框（以主工作区可用宽 1048px、高 652px 为例）

```
+--------------------------------------------------------------------------------------+
| 下载管理标题栏 h=68px px=24px  bg=--bg  下 1px --border-subtle                        |
| 下载管理 (16px/500)                        [引擎● 运行中·aria2] [添加云盘文件]        |
| 内建 aria2 引擎驱动 · 支持断点续传与多线程下载 (12px --muted)   [重启引擎] [+ 添加链接任务](蓝主钮) |
+--------------------------------------------------------------------------------------+
| aria2 连接失败持久警示条（仅引擎异常时出现，h=44px mx=24px mt=12px --danger-bg 底）    |
| [!] aria2 引擎连接失败：本地 RPC 端口未响应  [重启 aria2 引擎] [重试连接]              |
+--------------------------------------------------------------------------------------+
| 筛选工具条 h=52px px=24px gap=8px                                                     |
| [全部 18 | 下载中 2 | 已完成 15 | 异常 1]  [搜索任务名… 220px]     [全部暂停][全部恢复][清除已完成记录] |
+--------------------------------------------------------------------------------------+
| 下载任务表格（表头 h=36px sticky，行高 var(--row-h) 默认36，最小支持展开错误行）        |
| [ ] 名称                | 大小(已完成/总)   | 进度          | 速度    | 状态   | 操作     |
| [ ] File图标 视频.mkv   | 1.2 GB / 4.0 GB  | [====---] 31% | 6.2MB/s | 下载中 | 暂停 删除|
|     C:\...\视频.mkv(小字)                                                              |
| [ ] 压缩包.zip          | 800 MB / 800 MB  | [=======]100% | —       | 已完成 | 打开 删除|
| [ ] 镜像.iso            | 0 B / 3.4 GB     | [-------]  0% | —       | 出错   | 重试 删除|
|     错误摘要：下载链接已过期（403），可重试换链（12px 红字就地展示）                     |
+--------------------------------------------------------------------------------------+
| 底部由全局传输汇总栏(36px) + 状态栏(28px) 照常收尾（页内任务区独立滚动）                 |
+--------------------------------------------------------------------------------------+
```

#### 详细规格

**A. 页面标题栏（高 68px，padding 0 24px，flex 两端对齐）**
- 左侧：标题「下载管理」（`--text-lg` 16px / 字重 500，`--ink`）+ 下一行副标题「内建 aria2 引擎驱动 · 支持断点续传与多线程下载」（`--text-xs` 12px，`--muted`，margin-top 4px）。
- 右侧（gap 8px，全部垂直居中）：
  1. **引擎状态徽章**（非按钮胶囊，圆角 6px，padding 4px 8px，12px，语义底 + 语义深字，左侧 6px 状态圆点）：
     - 由后端 `DownloadEngineStatus` 驱动（`download://status` 事件 + 挂载调 `get_download_engine_status`），副提示用后端中文 `message`：`running` → `--success-bg`/`--success-ink` 绿点「引擎运行中 · aria2」（`:data-status="running"`）；`starting` → `--surface-inset`/`--ink-secondary`「正在连接…」（`:data-status="starting"`）；`disconnected`/`error`/`stopped` → `--danger-bg`/`--danger-ink` 红点「连接中断」/「连接失败」/「引擎已停止」（测试断言统一 `:data-status="error"`，真实枚举另存 `:data-engine-state`）。
  2. 「重启引擎」次按钮（`RotateCw` 16px，`data-testid="restart-engine-btn"`，title「重启下载引擎」）：平时普通 1px 描边；当 `state` 为 `error` 或 `disconnected`（或刚捕获 `ERR_ARIA2_CONNECT:`）时**醒目实底 `--danger` 白字**并紧邻徽章右侧。点击调 `restart_aria2_engine()`，loading「正在重启…」直至返回且收到 `download://status` 的 `running`；失败用 `parseIpcError` 展示中文。
  3. 「添加云盘文件」次按钮（`CloudDownload` 或 `HardDriveDownload` 16px，`data-testid="add-cloud-download-btn"`）：点击弹出云盘文件选择器弹窗（复用 `MoveCopyDialog` 的目录树，但改为**文件+文件夹多选列表**，默认记住上次浏览的云盘路径；若当前已在「我的文件」且有选中项则可直接带入选中项），确认后逐条取直链并作为 aria2 任务入队。若直接切回「我的文件」选择也可以，但弹窗内选择不打断下载管理浏览——本契约采用**弹文件选择器弹窗**。
  4. 「添加链接任务」**实心蓝主按钮**（`Link2` / `Plus` 16px + 白字文案，`data-testid="add-link-btn"`，`title="添加 HTTP/HTTPS 链接下载任务"`）：打开「添加 URL 下载」对话框（见 B）。
- 标题栏不放设置齿轮，设置统一由 TopToolbar 全局设置入口与工具条右侧「设置」文字按钮进入（见 §2.5）。

**B. 「添加 URL 下载」对话框 `AddDownloadUrlDialog`（宽 560px）**
- 标题：「添加链接任务」（16px/500），右上角 `X` 关闭。
- Label 1：「下载链接（每行一个，支持 http:// 或 https://）」，下方多行 `<textarea rows="5">`（`data-testid="download-url-input"`，等宽字体 12px，placeholder 给两条真实格式示例如 `https://example.com/file.zip`，每行一条）。输入框下方小字实时提示（`data-testid="url-validation-hint"`）：「已识别 N 个有效链接」（无无效项时 `--muted`；若存在非法行则红字列出第几行「第 2 行不是有效的 http(s) 链接」并禁用提交；粘贴完整 URL 列表自动去空行与首尾空白）。
- Label 2：「保存目录」，横向行：路径输入框（flex:1，`data-testid="download-save-dir-input"`，默认填入已配置的默认下载路径）+「浏览…」次按钮（`data-testid="download-save-dir-browse"`，调 `@tauri-apps/plugin-dialog` 选目录）。输入框下方路径校验提示区复用 §2.5 规则（选中目录不可写红字提示，合法时灰字「文件将保存到此目录，重名时自动追加 (1)」或红字「重名冲突：目录下已存在同名任务/文件，将自动重命名」——本契约定为默认**自动重命名并在提示中写明**，避免直接拒绝用户；若输入重复 URL（与当前输入内其他行重复、或与下载列表中未完成的 URL 相同）则给出重名校验提示：「包含重复链接，已开始自动去重 / 该链接已在下载列表中」）。
- 底部按钮：次按钮「取消」+ 主按钮「开始下载」（`data-testid="add-download-confirm-btn"`，loading 文案「正在创建任务…」）。成功后关闭弹窗、Toast「已添加 N 个下载任务」、主区自动切到「全部」或「下载中」筛选以便用户看到新任务；失败（引擎未连接）时**弹窗保持打开**，表单内红字显示「aria2 引擎未连接，任务未创建。请先点击「重启引擎」或稍后重试」+ 同时发 Toast 双反馈（不直接甩 RPC JSON）。

**C. 顶部筛选与批量工具条（高 52px，padding 0 24px，gap 12px，底 `--bg`）**
- 状态筛选分段控件（`role="tablist"` 或单选按钮组，背景 `--surface-inset`、padding 2px、圆角 8px，每段高 28px、左右 padding 10px、12px 文案）：「全部 (18)」「下载中 (2)」「已完成 (15)」「异常 (1)」（数字带括号与空格，`tabular-nums`；激活段 `--surface` 底 + `--shadow-sm` 或无阴影用 `--accent-soft` 底 + `--accent-ink` 字，本契约用 `--surface` 底 + 1px `--border` 激活外框 + `--ink` 字重 500）。`data-testid="download-filter"`，每个分段按钮带 `data-filter="all|active|complete|error"`（与后端 `DownloadStatus` 一致）。计数：「异常」=`status === 'error'`；「下载中」=`active` + `waiting`；「已完成」=`complete`；「全部」排除 `removed`。
- 搜索任务名输入框（`data-testid="download-search-input"`，宽 220px，高 30px，左 `Search` 14px 图标，placeholder「搜索任务名…」，仅匹配文件名/保存路径子串）。
- 右侧操作组（margin-left: auto，均为 28–30px 高次按钮，12–13px 文案）：「全部暂停」（`Pause` 14px，无活动任务时禁用）、「全部恢复」（`Play` 14px，无暂停任务时禁用）、「清除已完成记录」（`Eraser` 14px，只清除状态为 completed 的记录，**绝不删除磁盘文件**，无需二次确认但执行后 Toast「已清除 N 条已完成记录（文件保留在磁盘上）」）、「设置」文字按钮（`Settings` 14px + 文案，`data-testid="download-settings-btn"`，打开 §2.5 设置模态框）。

**D. 下载任务表格列定义**

| 列 | 宽度（≥1280 主区） | 对齐 | 内容与规则 |
|---|---|---|---|
| 勾选框 | 36px | 居中 | 表头全选、行选（用于后续批量操作扩展；批量工具栏当前作用于全局全部任务） |
| 名称 | flex:1（min 240px） | 左 | 上排 16px 类型图标 + `task.name`（或 `out` 文件名，单行省略）；下排 12px `--muted` 显示保存目录 `task.dir`，整格 `title` 显示完整本地路径 `dir + out`（云盘来源 `sourceKind` 为 `cloud` 时附 `remotePath`） |
| 大小 | 156px | 右（padding-right 16px） | 取 `completedBytes` / `totalBytes` 格式化「已完成 / 总大小」，如 `1.2 GB / 4.0 GB`（`tabular-nums`）；`totalBytes` 为 0 未拿到时显示 `已下载值 / 未知大小` |
| 进度 | 168px | 左 | 百分比 = `Math.round((task.progress ?? 0) * 100)`（`progress` 为 0..1 小数），上排 6px 进度条（宽 108px）+ 右侧百分比 `31%`；出错时进度条变 `--danger`，下方 12px `--danger-ink` 错误摘要（优先直接展示后端已映射成中文的 `errorMessage`，为空再按 `errorCode` 查表兜底） |
| 速度 | 96px | 右 | `status === 'active'` 时实时格式化 `speedBps`（如 `6.2 MB/s`，`tabular-nums`）；暂停、排队、完成、出错均显示 `—`（`--muted`） |
| 状态徽章 | 88px | 左 | 圆角 6px padding 2px 6px 12px 字，五色严格按下表：下载中（蓝）、排队中（灰蓝）、已暂停（琥珀）、已完成（绿）、出错（红） |
| 操作 | 148px | 右 | 按状态动态显示文字/图标小按钮（高 26px，padding 0 6px，12px，ghost 样式）：见状态操作表 |

- **状态徽章配色精确值**：
  - 下载中（`active`）：底 `--accent-soft`、字 `--accent-ink`、文案「下载中」
  - 排队中（`waiting`）：底 `--surface-inset`、字 `--ink-secondary`（边框 1px `--border` 区分底色）、文案「排队中」
  - 已暂停（`paused`）：底 `--warning-bg`、字 `--warning-ink`、文案「已暂停」
  - 已完成（`complete`——后端枚举字面量是 `complete` 非 `completed`）：底 `--success-bg`、字 `--success-ink`、文案「已完成」
  - 出错（`error`）：底 `--danger-bg`、字 `--danger-ink`、文案「出错」
  - （`removed` 状态后端会清理/隐藏，前端计数与列表默认过滤不展示）
- **操作列按状态动态显示**（每个按钮 `title` 完整，`data-testid` 固定，带 `data-gid`）：
  - 下载中：`暂停`（`download-task-pause-btn`）｜`删除`（`download-task-delete-btn`，红字 `--danger-ink`）
  - 排队中：`暂停`（`download-task-pause-btn`）｜`删除`（`download-task-delete-btn`）
  - 已暂停：`恢复`（`download-task-resume-btn`）｜`删除`（`download-task-delete-btn`）
  - 出错：`重试`（`download-task-retry-btn`，`--accent-ink` 强调）｜`删除`（`download-task-delete-btn`）
  - 已完成：`打开文件夹`（可选次要，若 Tauri opener 支持 reveal）｜`删除`（`download-task-delete-btn`，文案即「删除」，点击同样走移除确认弹窗，提示默认保留磁盘文件）
- **行与单元格测试锚点（写死）**：行 `<tr data-testid="download-task-row" :data-gid="task.gid" :data-name="task.name">`；五个内容单元格容器分别加 `data-testid="download-task-name"`、`download-task-size`、`download-task-progress`、`download-task-speed`、`download-task-status`（状态容器同时写 `:data-status="task.status"`，方便测试断言五色状态切换）。

**E. 移除下载任务确认（`RemoveDownloadTaskDialog`）**
- 标题：「移除下载任务？」（宽 440px）。
- 正文（14px `--ink`）**固定使用 IPC 契约原文，一字不改**：
  「仅移除下载任务记录，不会删除已下载到本地的文件；未完成的临时文件（.aria2 控制文件及已下载部分）也会保留在磁盘上，稍后重试可继续下载。」
- **不放任何「清理临时文件/删除本地文件」复选框**（后端 `remove_download({ gid, deleteFiles? })` 首版**强制只移除记录、不删本地文件**，`deleteFiles: true` 也会被后端忽略——UI 绝不放误导开关）。
- 底部按钮：次按钮「取消」+ 确认按钮「移除任务」（红字 + `1px solid var(--danger)` 描边，`data-testid="download-remove-confirm-btn"`）。点击调 `remove_download({ gid, deleteFiles: false })`，经 `download://updated` 快照自动移除行并 Toast「已移除下载任务记录（本地文件已保留）」；若引擎异常返回 `ERR_ARIA2_CONNECT:`，用 `parseIpcError` 弹中文错误 Toast 且保留原列表行。

**F. aria2 常见报错码 → 中文可读映射表（前端 `formatDownloadError(code, rawMessage)`）**

后端已在 `errorMessage` 提供中文友好提示（优先直接展示）；`errorCode` 为 aria2 字符串码（如 `"22"`）。下表用于补充「建议操作提示」（或 `errorMessage` 为空时兜底），严禁抛 RPC JSON 或英文堆栈：

| aria2 错误码 / 特征 | 中文错误摘要（列表行内显示） | 建议操作提示（`title` 或详情展开） |
|---|---|---|
| `errorCode="1"` / 连接超时（timeout, ETIMEDOUT） | 网络连接超时 | 检查网络连接或代理设置后点击「重试」；若是云盘链接，重新获取直链后重试 |
| `errorCode="3"/"22"` 且 HTTP 403 | 下载链接已过期（403），可重试换链 | 预签名直链约 15 分钟失效。云盘文件请点击「重试」（自动重新换取新直链再续传）；外部 URL 请更新链接 |
| HTTP 401 / `"22"` 401 | 下载权限校验未通过（401） | 登录状态可能过期或链接需要鉴权，请重新登录或检查链接有效性 |
| `errorCode="5"/"8"/"9"` 磁盘空间不足（No space left / ENOSPC） | 磁盘剩余空间不足，无法继续下载 | 请清理目标磁盘空间或修改默认下载路径到其他磁盘后重试（提供「去设置改路径」快捷按钮打开 §2.5） |
| `errorCode="6"/"7"` 路径无效（Invalid argument / cannot create file / 非法字符） | 保存路径无效或包含非法字符 | 打开「下载与传输设置」检查默认下载路径是否有效且可写 |
| `errorCode="11"/"12"` 文件已存在或重定向问题 | 目标文件已存在或无法写入 | 可在设置中检查目录权限，或开启自动重命名 |
| `errorCode="4"/"14"` 连接断开 / 对端重置 | 网络连接中断 | 可直接点击「重试」，aria2 将从已下载进度断点续传 |
| 其他未识别错误 | 下载失败（错误码 XX），点击重试 | `title` 中保留原始 errorCode 与简短原始 message 供排查；重试按钮照常可用 |

- **重试语义**：前端只调 `retry_download({ gid })`：后端对 `sourceKind === 'cloud'` 任务按 `remotePath` **重新解析最新直链**并复用原 `dir`/`out` 保证 `.aria2` 断点续传（无 `.aria2` 有部分文件则 `allow-overwrite` 处理），返回**新 gid** 并清理旧停止记录。前端直接替换随后的 `download://updated` 快照即可，不按旧 gid 手动合并。注意 `resume_download` 只对 `paused`/`waiting` 生效，对 `error` 调用返回 `ERR_TASK_STATE:`，因此出错行必须显示「重试」而非「恢复」。

### 2.4 上传任务管理视图（独立主区页面 `UploadTasksView`）

侧栏点「上传任务」时进入本页面，与「下载管理」彻底分开：
- 顶部标题栏（68px，同下载页对齐）：标题「上传任务」（16px/500）+ 副标题「上传到当前云盘 · 并发与限速可在设置中统一调整」（12px `--muted`）；右侧「上传文件」主按钮（`--accent`，触发文件选择上传到指定云盘目录，默认当前云盘路径或根目录）+ 次按钮「上传设置」（打开 §2.5 设置模态框）。
- 筛选工具条（52px）：分段控件「全部 / 上传中（含排队）/ 已完成 / 失败」+ 搜索文件名 + 右侧「全部暂停」「全部恢复」「清除已完成记录」。
- 表格复用 `TransferTaskRow` 的视觉规格但按 36px 行高铺开（列：勾选、名称[含目标云盘目录小字]、大小[已传/总大小]、进度[进度条+%]、速度[实时或 `—`]、状态徽章[上传中蓝/排队中灰蓝/已暂停琥珀/已完成绿/失败红]（后端 `TransferTask.status` 为 `queued|running|paused|completed|failed|canceled`，字段 `transferredBytes`/`totalBytes`/`speedBps`/`error`）、操作[暂停/继续/重试/取消或移除记录]）。失败原因（如「网络中断」「云盘目录无写入权限」）在名称下方 12px `--danger-ink` 显示。
- 空状态：图标 `ArrowUpFromLine` + 「暂无上传任务」+ 正文「从我的文件拖拽文件进来，或点击右上角「上传文件」开始上传」+ 主按钮「上传文件」。

### 2.5 「下载与传输设置」模态框 `TransferSettingsDialog`

#### 入口（三处共用同一弹窗组件与 `data-testid`）
1. TopToolbar 右上角齿轮按钮（`data-testid="settings-entry-btn"`）——全局随时可开。
2. 下载管理页工具条右侧「设置」按钮（`data-testid="download-settings-btn"`）。
3. 底部传输抽屉汇总栏「设置」按钮（复用原抽屉设置入口，`data-testid="transfer-settings-btn"`）。

#### 布局与尺寸（宽 560px，高度自适应内容约 520px，`BaseModal` 承载）
```
+-----------------------------------------------------------------------+
| 下载与传输设置                                                     [X] |
|-----------------------------------------------------------------------|
| 下载并发与上传并发（左右两栏或上下两组，每组 padding-bottom 16px）        |
| 同时进行的下载任务数        [-] [  4  ] [+]  个任务   （范围 1–32）      |
|   超出并发数的任务会自动排队等待，修改立即生效。                          |
| 同时上传的任务数            [-] [  3  ] [+]  个任务   （范围 1–16）      |
|   独立于下载并发，互不占额度，修改立即生效。                              |
|-----------------------------------------------------------------------|
| 默认下载路径                                                          |
| [ D:\Users\xxx\Downloads\139PanNext                  ] [浏览…] [校验路径]|
| ● 路径有效且可写 · 剩余磁盘空间 128.4 GB   （绿色 --success-ink，或红字错误）|
| [未保存的更改]  （仅 dirty=true 时显示的琥珀色小标签 --warning-bg/ink）  |
|-----------------------------------------------------------------------|
| 底部状态/提示行（左）              [取消]  [保存并生效]（蓝色主按钮右）   |
+-----------------------------------------------------------------------+
```

#### 字段与交互细则
1. **「同时进行的下载任务数」**：
   - 数字步进框组件 `NumberStepper`：`-` 按钮（32×32，`Minus` 14px，到 min 1 禁用）+ 中间 `<input type="number" min="1" max="32">`（宽 64px 居中，`tabular-nums`，`data-testid="download-concurrency-input"`）+ `+` 按钮（到 max 32 禁用）+ 右侧单位与范围说明（`12px --muted`：「个任务（1–32）」）。
   - 直接键盘输入允许，失焦或点保存时钳制在 1–32（若输入空或非数字，红字提示「请输入 1–32 之间的整数」并标脏阻止保存，不静默改成奇怪值）。改动后调用后端热更新 aria2 `max-concurrent-downloads` 全局选项，说明文案写明「超出任务自动排队，修改立即生效（保存后生效）」——统一口径：**点「保存并生效」后立即应用；若已即时改了 aria2 运行参数也须与本地表单同步回滚（为简单可靠，本契约定为：所有改动先存本地 draft，点「保存并生效」一次性提交后端生效并写 localStorage 持久化）**。上方步进框右侧文案保持「超出任务自动排队，保存后立即生效」。
2. **「同时上传的任务数」**：同结构步进框，min 1 max 16，默认 2，`data-testid="upload-concurrency-input"`，单位「个任务（1–16）」，说明「独立于下载并发，上传任务互不占下载队列名额，保存后立即生效」。
3. **「默认下载路径」**：
   - 行内：可编辑 `<input>`（`data-testid="default-download-path-input"`，placeholder「选择或输入默认下载目录绝对路径」，默认填当前已生效路径）+「浏览…」按钮（`data-testid="browse-download-dir-btn"`，打开 Tauri 原生目录选择器，选完填入输入框并触发 `dirty=true` 与自动预校验）+「校验路径」按钮（`data-testid="validate-path-btn"`，次按钮，主动调后端校验当前输入框路径）。
   - **路径校验结果提示区**（输入框下方固定预留一行 20px 高度，`data-testid="path-validation-msg"`，防止布局跳动）：
     - 校验中：灰字「正在检查目录权限与磁盘空间…」
     - 校验通过：绿字 `CircleCheck` 14px + 「路径有效且可写 · 剩余磁盘空间 xx GB」（`--success-ink`，数值 `tabular-nums`）
     - 校验失败：红字 `CircleAlert` 14px + 具体中文原因（如「目录不可写，请检查文件夹权限或换用其他目录」「路径包含 Windows 非法字符」「无法创建该目录（父目录不存在或受系统保护）」），**校验失败时点「保存并生效」不关闭弹窗、不保存**，并把焦点定位回路径输入框。
   - **未保存标记**：任一字段相对已保存快照变化（`isDirty === true`）时，在路径区上方或底部按钮左侧显示琥珀色小标签「未保存的更改」（`--warning-bg` 底 `--warning-ink` 字，`data-testid="settings-unsaved-badge"`）。「校验路径」按钮调 `validate_download_dir({ path })`，返回 `Promise<DownloadDirValidation>`（`{ valid, normalizedPath, writable, freeBytes, error }`）——**是 Ok 返回不抛异常**，按 `res.valid` 渲染：成功回填 `normalizedPath` 并用 `freeBytes` 换算剩余 GB 显示绿字，失败用 `error` 显示红字。点「保存并生效」前**前端自动先执行一次路径校验**，通过后才提交保存接口（保存接口 `set_transfer_settings({ settings })` 内部会再校验一次双保险——**注意该命令参数嵌套在 `settings` 对象中**，是平铺规则的特例；必须把 `get_transfer_settings()` 返回的 `maxUploadBps`、`maxDownloadBps` 原样合并进 `settings` 一起提交，防止只传三个字段导致限速被清零）。
4. **底部按钮行**（右对齐 gap 8px，左侧放 dirty 提示或保存状态）：
   - 「取消」（`data-testid="settings-cancel-btn"`）：若 `isDirty` 为 true，弹**轻量二次确认**（内嵌在设置弹窗上方的确认条或小型确认框，文案「有未保存的更改，确定放弃并关闭吗？」按钮「继续编辑」/「放弃更改并关闭」）；若无改动直接关闭。Esc 同「取消」逻辑。
   - 「保存并生效」（`data-testid="save-settings-btn"`，实心蓝主按钮）：点击后进入 loading（`data-loading="true"`，文案「正在保存…」，按钮禁用防重复点击）→ 先自动校验路径（若红字失败直接中止恢复按钮态）→ 合并完整 `TransferSettings`（保留原 `maxUploadBps`/`maxDownloadBps`）调 `set_transfer_settings({ settings })` → 成功后更新 `settingsStore`、持久化 localStorage（兜底）、立即更新下载页默认路径显示，关闭弹窗并弹 Toast **「下载/上传并发与保存路径已保存并生效」**（原文一致）。

#### aria2 连接失败的 Banner / Toast 双层反馈设计
- **持久 Banner**（挂在 `DownloadManagerView` 标题栏正下方，margin `12px 24px 0`，最小高 44px，圆角 8px，`background: var(--danger-bg)`、文字 `var(--danger-ink)`、左侧 1px 实色图标 `TriangleAlert` 18px——注意遵守禁侧条纹铁律，所以外框用完整 `1px solid` 语义边框或不加边框纯底色块，本契约用纯 `--danger-bg` 色块 + 左侧图标）：
  - `data-testid="aria2-error-banner"`，`role="alert"`，**持续显示直到连接恢复**（不自动消失，不靠 Toast 一闪而过）。
  - 文案结构：「aria2 引擎连接失败：{中文原因摘要}」（默认如「本地下载服务未响应或尚未启动」；原始连接错误放 `title`）。
  - 右侧两个按钮：「重启 aria2 引擎」（`data-testid="banner-restart-engine-btn"`，实心红小按钮或深红描边白底高对比按钮，点击 loading 调重启）与「重试连接」（`data-testid="banner-retry-connect-btn"`，次按钮，仅重新握手 ping 引擎，不杀进程）。
  - 引擎恢复在线后 Banner 自动收起（`height` 或 `v-if` 过渡 150ms），`engine-status-badge` 同步变绿「引擎运行中 · aria2」，同时发一条成功 Toast「下载引擎已恢复连接」。
- **任务启动失败 / 路径不可写双反馈**：既在发起操作的表单/弹窗内用红字就地显示具体原因（弹窗不关闭、输入内容不丢），又通过根级 Toast 发一条失败摘要（6s，带「打开设置」action 按钮跳路径设置）。

### 2.6 响应式与窗口收缩规则（960×640 最小窗口保证）

| 窗口宽度 | 行为 |
|---|---|
| ≥1280px（基准） | 侧栏 232px；搜索框弹性最大 320px；表格「名称/大小/修改时间/操作」全显；TopToolbar 文案按钮完整显示。 |
| 1080–1279px | 侧栏 232px 保持；搜索框最大宽缩至 220px；TopToolbar「新建文件夹」保留图标+文字或仅保留文字（优先保留文字，压缩搜索框宽度）；表格「修改时间」宽缩至 140px。 |
| 960–1079px（含最小窗口） | **左侧目录树自动收起为 60px 图标栏**（显示我的文件/下载管理/上传任务/分享链接四个图标 + 底部展开把手；用户手动点 `Ctrl+B` 可临时展开覆盖，或在 60px 图标栏上点「展开目录树」弹出浮层树，推荐浮层树避免挤压主区）；文件表格隐藏「修改时间」列（大小保留 104px，操作列缩为 96px）；下载管理表格隐藏「速度」独立列并把速度合并到进度条下方小字；搜索框宽缩至 160px；TopToolbar 图标按钮全部保持 32×32 纯图标。 |
| 窗口高度 <700px（如最小 640px） | 侧栏容量卡片压缩为单行紧凑条（只显示进度条 + 「剩余 xx GB」一行，隐藏「DPAPI 凭据加密」长文案改放 `title`）；目录树最小保留 120px 高可滚动；传输抽屉展开高度降为 `min(320px, 42vh)`。 |

所有可点击图标按钮在桌面鼠标精度下最小 **28×28px**（工具栏与独立操作最小 **32×32px**），相邻按钮间距 ≥4px（工具栏组内 ≥8px）。

---

## 3. 登录对话框设计 `LoginDialog`

### 3.1 容器与通用规范
- **已登录账号显示**：直接渲染后端 `AppStatus.accountMasked`（后端已脱敏如 `138****8000`），前端不自行裁切账号字符串。
- **登录进度事件驱动**：内嵌与外部浏览器登录统一监听 `login://status`（payload 即 `LoginProgress { running, mode: 'embedded'|'external'|null, stage, message, done, error }`），挂载时先调一次 `get_login_progress()` 对齐已有任务。三步进度映射：`opening` → 第 1 步进行中；`waiting_browser`/`capturing` → 第 2 步进行中（下方实时显示 `message`）；`verifying` → 第 3 步进行中。`done === true && !running` 时调 `get_status()` 更新账号与容量、关弹窗并 Toast「登录成功」；`running === false && !done`（`canceled`/`failed`）时停止 loading，`failed` 显示 `error` + 「重试」按钮，`canceled` 显示「已取消登录」。命令：`login_embedded_start()` / `login_embedded_cancel()`（内嵌）、`login_external_start()` / `login_external_cancel()`（外部兜底，独立临时 profile 自动清理，最长 300s）。
- **手动登录命令参数**：Authorization → `login_with_authorization({ authorization })`（后端自动 strip `Basic ` 前缀；切存储域在登录成功后调 `list_dir({ domain, cloudId })`，不要把 `type`/`cloud_id` 塞进该命令）；Cookie → `login_with_mail_cookies({ mailCookies })`（key 是 `mailCookies`）。
- 宽度 **540px**（最大不超过 `min(540px, 94vw)`），最大高度 `88vh`，内部内容区超高滚动、底部按钮吸底。圆角 10px，`--surface` 底，1px `--border` + `--shadow-lg`。
- 遮罩：`--overlay-backdrop`，点击遮罩默认关闭（但当「内嵌窗口登录进行中」或「登录请求提交中」时点击遮罩只抖动提示一次「登录进行中，请先点击「取消」或等待完成」，防误关丢状态；Esc 同理转为触发取消确认或直接取消进行中的登录轮询）。
- 焦点陷阱：打开时焦点移到当前选项卡的第一个主输入框/主按钮；Tab / Shift+Tab 在对话框内循环；关闭后焦点返回触发登录的按钮。
- 标题栏（padding 16px 20px 0）：标题「登录中国移动云盘」（`--text-xl` 20px，字重 500）+ 右侧 `X` 20px 关闭按钮（32×32，`aria-label="关闭登录对话框"`，严禁使用叉号 Unicode 字符（U+2715 等））。
- **已登录横幅区**（仅已登录状态显示，位于标题下方、选项卡上方）：浅 `--info-bg` 或 `--surface-inset` 圆角 8px 条（padding 10px 12px）：左侧状态点 + 「当前已登录：138****1234」（脱敏规则：11 位手机号保留前 3 后 4，中间 4 个 `*`；邮箱保留首字符与 `@` 后域名；Authorization 账号只显示尾号 4 位），右侧危险次按钮「退出登录（清除本机凭据）」（`LogOut` 16px，红字 `--danger-ink` + 1px `--border` 或 `--danger-bg` 底）。点击弹**二次确认框**：标题「退出登录？」正文「将清除本机经 DPAPI 加密的登录凭据，正在进行的传输任务会取消。此操作不会影响云盘上的文件。」按钮「取消」/「确认退出并清除凭据」（红色实心）。确认后调用后端退出接口并清空 store。

### 3.2 四个选项卡（顺序固定，默认选中第 1 个）

选项卡栏（高 36px，下 1px `--border-subtle`，按钮间距 16px，底部激活条 2px `--accent`、激活文字 `--accent-ink` 字重 500，其余 `--ink-secondary`；禁止用药丸 badge）：
1. 「内嵌窗口登录（推荐）」
2. 「Authorization 导入」
3. 「账号密码登录」
4. 「邮箱 Cookie 快登」

每个选项卡面板统一 `padding: 16px 20px 20px`，底部统一操作行（高度 48px 预留，含状态文案）：左侧为就地反馈文字（成功绿 `--success-ink`、失败红 `--danger-ink`、进行中含小 spinner），右侧主按钮（高 34px，padding 0 16px，圆角 6px）+ 次按钮「取消」（关闭对话框或取消当前进行中的登录流程）。

#### ① 内嵌窗口登录（推荐）——默认页
- 说明文字（14px `--ink-secondary`，行高 1.55）：「在应用内打开中国移动云盘官方登录窗口，支持扫码、账号密码和短信验证。登录成功后凭据会自动经 Windows DPAPI 加密保存在本机。」
- 安全补充一行（12px `--muted`）：「登录窗口使用独立隔离环境，不会读取你日常浏览器的其他网站数据。」
- 主按钮区：实心蓝大按钮「打开登录窗口」（`data-testid="embedded-login-btn"`，宽 100%，高 38px，图标 `MonitorPlay` 或 `ExternalLink` 16px）。
- **实时进度提示区**（点击后展示，最小高 96px，圆角 8px，`--surface-inset` 底，padding 12px）：
  - 步骤列表（3 步，每步左侧 16px 状态图标：未开始空心圆 / 进行中 `LoaderCircle` 旋转 / 已完成 `CheckCircle2` `--success` / 失败 `XCircle` `--danger`）：
    1. 「正在启动内嵌登录窗口…」
    2. 「等待你在窗口中完成扫码或账号验证…」（副提示 12px `--muted`：「完成后无需手动复制任何内容，本窗口会自动识别」）
    3. 「已获取登录凭据，正在加密保存并验证…」
  - 底部状态行显示后端返回的最新 message（12px `--ink-secondary`），失败时给出可操作的下一步（如「未检测到登录态，窗口可能已被关闭。请重新打开登录窗口，或改用下方兜底方式。」）+「重试」按钮。
- 进行中的按钮变为「取消登录」（`--surface` 次按钮样式，点击通知后端关闭内嵌登录窗口并停止轮询）。
- 分隔线（上下 margin 16px）后下方小按钮（ghost 文字按钮，12px，`--accent-ink` 字色，图标 `Globe` 14px）：「内嵌窗口失败？使用外部浏览器兜底登录」——点击调用 Rust 外部浏览器 + CDP 抓取登录流程，进度同样复用上方进度提示区（文案改为「已拉起外部浏览器，请在浏览器中完成登录…」），并提示「请勿关闭新打开的浏览器窗口，登录成功后会自动关闭」。

#### ② Authorization 导入
- Label（可见 `<label>`，13px `--ink-secondary`）：「Authorization（base64 编码的 pc:account:token）」
- 输入框行：密码掩码输入框（`type="password"`，`data-testid="auth-input"`，高 36px，placeholder「粘贴 authorization 字符串」），右侧紧贴一个「显示/隐藏」切换按钮（`Eye` / `EyeOff` 16px，`aria-label="显示或隐藏 Authorization"`，切换 `type` 为 `text`）。
- 下方次按钮（左对齐，高 32px，图标 `FileInput` 16px）：「从旧版配置一键导入」——**直接调用 `import_legacy_config()`（无参数）**：后端只读 `~/.cmcc139.json`（绝不修改原文件），自动提取授权与 Cookie 验证有效后写 DPAPI、返回 `AppStatus`。成功后直接关闭登录框、刷新 `authStore` 并 Toast「已从旧版配置导入并登录成功」；失败（`ERR_CONFIG:` / `ERR_NOT_FOUND:`）在按钮下方红字显示中文原因，弹窗不关闭、不清空输入框。
- 存储域参数行（若当前域为 family/group）：「存储类型」小下拉（同步主界面五个域中前四个）+ `cloudID` 输入框（按需显示）。
- 底部主按钮：「验证并登录」（`data-testid="login-submit-btn"`），提交中 loading 且禁用，文案变「正在验证…」。下方 12px `--muted`：「凭据将使用 Windows DPAPI 加密保存在 %APPDATA%\\139PanNext，不会上传到其他服务器。」

#### ③ 账号密码登录
- 说明条（`--info-bg` 底 `--info-ink` 字 12px，圆角 6px，padding 8px 10px）：「密码和短信验证码只在本次登录内存中使用，绝不写入磁盘。」
- 「手机号 / 邮箱」输入框（`autocomplete="username"`，placeholder「请输入 11 位手机号或邮箱」）。
- 「登录密码」输入框（`type="password"`，右侧眼睛切换，`autocomplete="current-password"`，placeholder「请输入登录密码」）。
- **短信验证码输入行（默认 `v-if` 隐藏，不占高度）**：当后端返回错误或消息包含 `SMS_REQUIRED:<code>` 时显示（解析 `<code>` 保留用于重提），并触发一次清晰提示：输入框上方出现「短信验证码已发送至你的手机（尾号 XXXX），请查收后填写」提示条（`--warning-bg` 底 `--warning-ink` 字，图标 `MessageSquare` 16px），输入框 placeholder「6 位数字验证码」，右侧或下方带「重新发送验证码」次按钮（60s 倒计时防连点）。前端把 `riskCode` 与首次输入的 `username`、内存态 `password` 暂存组件内（**绝不写 localStorage**）；用户输入 6 位验证码后调 `login_with_password({ username, password, smsCode })` 重试——**参数名为 camelCase `smsCode`，只需传 username/password/smsCode 三项，riskCode 无需回传**。
- 底部主按钮：「登录」（与 Authorization 共用 `data-testid="login-submit-btn"`，组件保证同时只挂载一个激活选项卡面板，或测试只匹配可见元素）。

#### ④ 邮箱 Cookie 快登
- Label：「139 邮箱 Cookie（需包含 Os_SSo_Sid 与 RMKEY 字段）」
- 多行输入框（`<textarea rows="4">`，等宽字体 `--font-mono` 12px，placeholder「从 mail.10086.cn 已登录会话中复制完整 Cookie 字符串粘贴到这里」）。
- 辅助说明 12px `--muted`：「仅用于换取云盘登录态；Cookie 过期后需重新粘贴，推荐使用内嵌窗口登录。」
- 底部主按钮：「登录」（同样使用 `data-testid="login-submit-btn"`，激活页可见）。

---

## 4. 关键交互流与弹窗规范

### 4.1 通用弹窗与反馈基线
- 所有模态框统一封装 `BaseModal.vue`：遮罩 `--overlay-backdrop`、圆角 10px、标题 `--text-lg`（16px/500）、底部按钮右对齐（次按钮在左、主按钮在右，间距 8px）、`role="dialog" aria-modal="true"`、`aria-labelledby` 指向标题 id；Esc 关闭（危险确认框执行中禁止关闭），关闭后焦点归还触发元素。
- **新建文件夹 `MkdirDialog`**（或主列表顶部内联新建行，本契约采用模态小框保证测试稳定与聚焦明确）：
  - 宽 420px，标题「新建文件夹」，Label「文件夹名称」，输入框默认聚焦（`data-testid="mkdir-input"`，placeholder「例如：项目资料」）。
  - 实时校验（12px 红字显示在输入框正下方，不遮挡其他控件）：不能为空、不能包含 `\ / : * ? " < > |`、不能以空格或点结尾、长度 ≤180 字符；与当前目录已有文件夹同名提示「当前目录已存在同名文件夹」。
  - 主按钮「创建」（`data-testid="mkdir-confirm"`，未通过校验时禁用），次按钮「取消」。成功后关闭弹窗、Toast「已创建文件夹「xxx」」、刷新当前列表并选中新文件夹、目录树父节点子项缓存失效以便展开时拿到新项。分享模式禁止触发。
- **重命名 `RenameDialog` 或行内编辑**：本契约优先采用**列表行内编辑**（像 Windows 资源管理器），同时保留模态兜底逻辑说明：
  - 触发方式：F2、右键「重命名」、或慢速二次单击已选中行名称（**仅 `personal_new` 域触发**；其它域右键项禁用、F2 忽略并给只读提示）。命令 `rename_item({ path, newName })`（camelCase 平铺）。名称文本变为 `<input>`（`data-testid="rename-input"`，行高内撑满，高 28px，蓝色 2px 边框），**默认值填当前完整文件名，并自动选中「主文件名」（不含最后一个 `.` 及其后的扩展名；`.gitignore` 这类点开头文件全选；文件夹全选）**。
  - `Enter` 提交（校验同新建文件夹；名称未变化直接退出编辑不发请求）、`Esc` 取消还原、点击行外其他位置视为提交（若非法则保持编辑态并聚焦提示错误，不静默丢输入）。
  - 提交中该输入框禁用并显示右侧小 spinner；成功后 Toast「已重命名为「新名」」；失败 Toast「重命名失败：具体原因」，**原行保留且恢复原名可再次按 F2 重试**。
- **移动 / 复制目标选择 `MoveCopyDialog`**（内置目录选择器弹窗，宽 520px）：
  - 标题分别为「移动 N 项到…」/「复制 N 项到…」，顶部一行说明被移动的首个项目名（超过 1 项显示「「xxx」等 N 项」）。
  - 主体上半部分（高 240px，边框 1px `--border` 圆角 8px，内部滚动）：远程目录树 `DirPickerTree`，从当前存储域根目录开始懒加载，每行只有 `Folder`/`FolderOpen` 图标 + 名称 + 展开箭头，单击选中目录（高亮 `--accent-soft`），双击展开。当前选中的目标路径实时显示在下方「目标位置」栏。
  - 主体下半部分：「或手动输入目标路径」输入框（placeholder「例如 /备份/2026」，输入合法绝对路径后自动同步高亮目录树对应节点；手动路径优先于树选中）。
  - **防呆校验（禁用确认按钮并显示具体原因）**：目标路径与被移动源所在目录完全相同 → 提示「源文件已在该目录下」（若后端支持同目录复制生成副本则复制模式放行，移动模式拒绝）；**目标目录等于任一待移动文件夹自身或其子目录**（路径前缀匹配且源是文件夹）→ 禁止确认，红字提示「不能将文件夹移动/复制到它自己或其子文件夹中」。非默认存储域（family/group）切换弹窗内目标域不支持跨域移动时，明确提示「跨存储域暂不支持直接移动，请使用下载后重新上传或先复制到同域」。
  - 底部主按钮「移动到此处」/「复制到此处」（`data-testid="move-copy-confirm"`）。提交中主按钮 loading；成功后 Toast「已开始移动 N 项 / 已提交移动」并刷新列表（移动是远程接口即时完成则直接刷新；大批量由后端任务处理时加入传输面板跟踪）。
- **删除二次确认 `DeleteConfirmDialog`**（宽 440px）：
  - 标题：「移入回收站？」（图标 `Trash2` 20px `--danger-ink` 置标题左侧可选）。
  - 正文（14px `--ink`）：「将把以下 **N** 项内容移入回收站，可在云盘回收站恢复：」
  - 文件名预览列表（`--bg` 底圆角 6px 容器，padding 8px 12px，最多显示**前 5 个文件名**，每行 1 个 12px 文件名截断 + 类型小图标；超过 5 个时最后一行 `--muted` 显示「…以及其他 N-5 项」）。
  - 补充说明（12px `--ink-secondary`）：「移入回收站后仍占用云盘空间，可在云盘回收站中还原或清空。」（后端 `remove_items` 已确认走 `/recyclebin/batchTrash` 批量回收站接口，非永久删除；仅 `personal_new` 域支持，其它域删除按钮已置灰）。
  - 确认按钮：**实心红**（底 `--danger`、hover `--danger-hover`、白字），文案具体带数量：「移入回收站（3 项）」（`data-testid="delete-confirm"`）。次按钮「取消」。`Enter` 不默认触发危险确认（防误按回车删除，仅 Tab 聚焦确认按钮后再按 Enter 才执行），Esc 直接取消。
  - **批量部分失败处理（`BatchOpResult { total, succeeded, failed }`，部分失败也返回 Ok）**：`failed.length === 0` 时正常 Toast「已将 N 项移入回收站」；若 `failed.length > 0`（哪怕 succeeded > 0），**不得只弹全成功 Toast**——弹警告色 Toast「已移入 X 项，Y 项失败」+ 可展开失败明细列表（逐项列出 `TaskFailure.path` 与 `parseIpcError(f.error).message` 中文原因），无论成败都重新调 `list_dir` 刷新（后端已清缓存），未删掉的项保持选中便于重试。`move_items({ srcPaths, dstDir, copy })` 共用此汇总交互（文案换「已移动/已复制 X 项，Y 项失败」）。
- **直链结果弹窗 `DirectLinkDialog`**（宽 560px，单文件触发；多选批量复制直链直接复制换行分隔的链接到剪贴板并 Toast「已复制 N 个下载直链」）：
  - 标题「文件下载直链」，副行文件名（`--muted` 12px）。
  - 只读 URL 框：`<input readonly :value="url" class="selectable-text">`（`data-testid="direct-link-url"`，等宽字体 12px，点击自动全选，方便手动复制）。
  - 有效期提示行（图标 `Clock` 14px + 12px `--ink-secondary` 文字）：「预签名链接约 15 分钟内有效，过期后请重新获取。」右侧可附获取时间（「获取于 14:32:05」）。
  - 数据来源：`get_download_url` 与 `share_download_url` **直接返回完整 URL string**（`Promise<string>`），前端原样填入只读框与剪贴板，**禁止自行拼接分隔符或拆改参数**（分享下载命令参数 `{ linkId, password, coId }`）。
  - 底部按钮组：「复制链接」（`Copy` 16px，主蓝按钮，`data-testid="direct-link-copy"`，调 `writeText(url)` 成功后按钮文案变「已复制」2 秒 + Toast「链接已复制到剪贴板」）＋「在浏览器打开」（`ExternalLink` 16px，次按钮，`data-testid="direct-link-open"`，调 `import { openUrl } from '@tauri-apps/plugin-opener'` 的 `openUrl(url)`——架构师已在 capabilities（仅 `main` 窗）配好 `opener:allow-open-url` 与 `opener:allow-default-urls`（默认 scope 覆盖 `http://*`/`https://*`），开箱直接可用；仅当系统无默认浏览器等极端失败时降级提示「请点「复制链接」粘贴到浏览器打开」，不抛英文异常）＋「关闭」ghost 按钮。
- **下载位置选择与内建 aria2 入队策略**：
  - **单文件下载**：默认调 `add_cloud_downloads({ items: [item], dir: 默认下载目录 })` 加入 aria2，不打断浏览；Toast「已加入下载：xxx.zip」附「去查看」action 跳下载管理页。「下载到…」用 `save({ defaultPath: item.name })` 选路径后调 `enqueue_download({ items: [item], localDir: 所选目录, singleFileSavePath: savePath })` 桥以支持自定义文件名。**文件夹不支持直接取直链**（`get_download_url` 对目录报错），文件夹行内/右键「下载」置灰并 `title="请进入文件夹后选择文件下载"`。
  - **多文件下载（N ≥ 2）或文件夹下载**：弹出应用内前置确认弹窗 `DownloadConfirmDialog`（宽 440px）：显示「即将下载 N 个项目，总大小约 xxx」，保存目录输入框（默认填入设置中的默认下载路径）+「浏览…」按钮 + 重名说明小字「同名文件将自动追加 (1) 避免覆盖」+ 主按钮「开始下载到此处」（`data-testid="download-confirm"`）。含多文件夹时各用原名在目标目录建同名子文件夹保持相对结构；确认后调 `add_cloud_downloads({ items, dir })` 创建 aria2 任务并跳转「下载管理」页；若 `AddDownloadsResult.failed.length > 0`，在页面顶部给部分成功汇总并可查看 `failed` 明细（同 BatchOpResult 规则）。
- **拖拽上传遮罩 `DropUploadOverlay`（严格对接 Tauri 原生 `native-drop`）**：
  - **监听机制（关键）**：主窗开启 Tauri 原生拖拽后 **HTML5 `drop` 不触发**，禁止依赖 HTML5 drop 上传。用窗口 `onDragDropEvent` 的 enter/over/leave 维护拖拽计数显示与隐藏遮罩（防闪烁；遮罩 `pointer-events: none` 不拦截落点）；实际落盘绝对路径统一 `listen('native-drop')` 收 `{ paths: string[] }`，在 `App.vue` 根级监听一次并 `unlisten` 清理。
  - 落点规则（与 IPC 契约一致）：**统一上传到「当前云盘目录 `currentPath`」**，拖到某个文件夹行上不自动改 `remoteDir`（遮罩文案也写当前路径）。调 `enqueue_upload({ localPaths: paths, remoteDir: currentPath })`（支持文件与文件夹绝对路径，后端递归展开目录、跳过符号链接，上限 5000 文件，每个文件生成一个 `TransferTask`）。
  - 视觉覆盖（`position: fixed; inset: 0; z-index: var(--z-drag-overlay); pointer-events: none`）：底色 `rgba(37, 99, 235, 0.08)`（深主题 `rgba(96, 165, 250, 0.12)`），整窗 `2px dashed var(--accent)` 虚线框（圆角 10px），中央浮卡（`--surface` 底 + `--shadow-lg` + padding 24px 32px）：`UploadCloud` 32px `--accent` 图标 + 「松开鼠标上传到：」（`--text-lg` 500）+ 第二行当前完整路径（如 `/工作/2026` 或「个人云新版 · 根目录」，`--accent-ink` 14px 500）。
  - 边界规则：**仅 `personal_new` 域且已登录允许上传**。其它域或未登录拖入时，遮罩改中性灰虚线（`--border-strong`）+ `Ban` 图标，文案「当前存储域仅支持浏览与下载（或请先登录）」，收到 `native-drop` 不入队只 Toast 提示原因。上传成功且抽屉收起时，汇总栏闪 `--accent-soft` 1s 并 Toast「已添加 N 个上传任务」。
- **分享链接错误与提取码状态**：
  - 输入为空点击「打开分享」：输入框下方就地提示「请先粘贴分享链接或输入 link_id」。
  - 链接不存在/已失效/被取消：主工作区居中展示空态/错误态卡（非弹窗，保留顶部链接输入框方便直接重输），图标 `Link2Off` 32px `--muted`，标题「分享链接无法打开」（16px/500），正文显示「该分享可能已被取消、链接已过期，或 link_id 不正确」（及后端具体原因），下方主按钮「重新输入」（聚焦顶部输入框）。
  - 提取码错误：就地提示「提取码不正确，请核对后重试」，不清空链接输入框，聚焦提取码框并全选。
- **全局五态文案表（所有视图必须覆盖，禁止白屏或只写「Error」）**：

| 状态 | 图标（Lucide） | 主标题（16px/500 `--ink`） | 正文说明（13px `--muted`） | 主操作按钮 |
|---|---|---|---|---|
| 未登录 | `UserRound` / `CloudOff` | 登录后查看你的云盘文件 | 使用中国移动云盘官方登录态，凭据经 DPAPI 加密保存在本机 | 「立即登录」（打开 LoginDialog） |
| 加载中（目录） | 骨架屏 | 无文字 spinner 刷屏 | 8 行骨架行（每行 36px：左 16px 方块 + 名称灰条宽 40% + 右 80px 灰条，微光动画在 reduced-motion 下关闭，骨架色 `--surface-inset`） | 表头保留可点禁用 |
| 加载中（目录树节点） | 节点右侧小 spinner | — | 不打断已展开的其他分支 | — |
| 空目录 | `FolderOpen` | 这个文件夹还是空的 | 拖拽文件到这里上传，或点击右上角「上传」开始 | 「上传文件」+ 次按钮「新建文件夹」（分享模式只显示「这个分享文件夹里没有文件」且无上传按钮） |
| 搜索无结果 | `SearchX` | 没有找到匹配「关键词」的文件 | 试试缩短关键词，或清空搜索查看全部 N 项 | 「清空搜索」 |
| 加载失败（网络/接口） | `CloudAlert` 或 `RefreshCw` | 文件列表加载失败 | 显示友好化原因（如「网络连接超时，请检查网络后重试」），原始错误详情放「查看详情」折叠小字（不直接裸抛堆栈） | 「重新加载」（重试）+ 次按钮「重新登录」（仅当错误为鉴权失效时显示） |
| 鉴权失效 / Token 过期 | `ShieldAlert` | 登录状态已过期 | 你的登录凭据已失效，重新登录后即可继续，已下载到一半的任务可在传输列表重试 | 「重新登录」 |
| 无权限 | `Lock` | 你没有访问此目录的权限 | 当前账号无权查看该共享群/家庭云目录，可切换其他目录或联系所有者授权 | 「返回上一级」+「返回根目录」 |
| 分享链接错误 | `Link2Off` | 分享链接无法打开 | 分享已取消/过期/提取码错误（具体见 §4.1 分享小节） | 「重新输入」 |

---

## 5. 交互细节、键盘与无障碍规范

### 5.1 键盘快捷键与 Tab 顺序

| 快捷键 | 作用 | 备注 |
|---|---|---|
| `↑` `↓` | 在文件列表中上下移动当前选中项（网格视图 `←` `→` 也支持） | 实现 roving tabindex（仅当前行 `tabindex=0`，其余 `-1`），滚动跟随 `scrollIntoView({block:'nearest'})` |
| `Shift+↑/↓` / `Shift+Click` | 范围多选 | 选中集变化不滚动页面 |
| `Ctrl+Click` / `Space` | 切换单项选中状态 | `Ctrl+A` 全选当前可见/当前目录项（输入框聚焦时 `Ctrl+A` 仍为输入框全选文字，不拦截！） |
| `Enter` | 文件夹进入；文件触发下载（或预览若后续提供） | 重命名/对话框输入态按输入框语义处理 |
| `Backspace` | 返回上级目录 | 输入框聚焦时不触发 |
| `Delete` | 对选中项弹出删除确认框（不直接静默删除） | 分享/未登录禁用 |
| `F2` | 重命名当前唯一选中项 | 多选时不响应并 Toast「请只选择一个项目进行重命名」 |
| `Ctrl+L` | 聚焦路径栏（面包屑切换为可编辑路径输入框，输入完整路径回车跳转，Esc 退出恢复面包屑） | 浏览器式体验 |
| `Ctrl+F` | 聚焦搜索框并全选已有文字 | — |
| `Ctrl+B` | 展开/收起侧边栏 | — |
| `Ctrl+J` | 展开/收起传输面板 | — |
| `F5` / `Ctrl+R`（拦截） | 刷新当前目录（在 Tauri WebView 中拦截默认整窗 reload，避免误刷新丢界面状态） | 浏览器预览模式下 `Ctrl+R` 让行给原生行为或 preventDefault 由产品定，建议统一 preventDefault 并刷新列表 |
| `Alt+←` / `Alt+→` | 历史后退 / 前进 | — |
| `Ctrl+N` | 新建文件夹（非分享模式） | — |
| `Ctrl+C` / `Ctrl+V`（可选增强） | 复制路径（未选文件文本时复制选中项到剪贴板内部格式，在目标目录 Ctrl+V 粘贴触发复制到该目录） | v0.1 可先只实现「复制当前路径」与右键复制/移动，快捷键标注为右键等价 |
| `Esc` | 优先层级：关闭右键菜单/下拉 → 取消重命名 → 取消文件选择（若无菜单打开）→ 关闭非阻塞对话框 → 关闭登录框（需确认进行中任务） | 严格按最内层浮层先关 |

**Tab 行进路线**：TopToolbar（存储域 → cloudID(若有) → 搜索 → 新建 → 上传 → 视图 → 密度 → 主题 → 登录账户）→ Sidebar（主导航 4 项 → 目录树 [树整体 1 个 Tab 停点，内部用 ↑↓/←→ 导航，遵循 WAI-ARIA TreeView] → 容量卡无可点则无停点）→ WorkBar（后退/前进/上级 → 面包屑链接组 → 复制路径 → 分享链接输入/打开(若在分享态) → 刷新）→ 文件列表（表头全选 → 排序按钮 → 当前行 → 当前行内操作按钮）→ 底部传输汇总栏按钮 → 状态栏登录入口。模态框打开时 Tab 焦点被陷阱锁定在框内。

### 5.2 无障碍硬性要求
- 所有纯图标按钮必须有 `aria-label`（与 `title` 一致或更完整），有可见文字的按钮不需要重复 `title` 除非被截断。
- 文件列表使用语义 `<table>`（`role="grid"` 可选；若用原生 table 保持原生 `<tr aria-selected="true">` 需 `role="grid"` 才合法，因此统一 `<table role="grid" aria-label="文件列表" aria-rowcount="...">`，表头排序按钮加 `aria-sort="ascending|descending|none"`）。
- 错误与必填除红色外必须有图标或文字说明（如 `CircleAlert` 图标 + 文案），不只靠颜色。
- 进度条使用 `<div role="progressbar" aria-valuenow="64" aria-valuemin="0" aria-valuemax="100" aria-label="xxx.zip 上传进度">`。
- Toast 容器 `role="region" aria-label="通知消息"`，单条消息 `role="status"`（成功/信息）或 `role="alert"`（失败）。
- 所有 transition 仅作用于 `background-color / color / border-color / opacity / transform`（侧栏宽度折叠除外，且支持 reduced-motion 降级）。

### 5.3 浮层与反馈清单（按 ui-judgment 三验）
| 浮层 | 挂载方式 | 视口内翻转与终态 | 关闭规则 |
|---|---|---|---|
| 存储域下拉 / 密度 / 主题 / 上传下拉菜单 | Teleport 到 body（`--z-dropdown`），锚定触发按钮 `getBoundingClientRect()` | 下方不足 200px 则向上开；右缘超窗则右对齐按钮；两侧都不够则高度钳制 `max-height` 内滚动 | 点外部关闭、Esc 关闭、选中项后关闭并焦点回触发钮 |
| 文件右键菜单 | Teleport 到 body（`--z-dropdown`），锚定鼠标坐标 | 右/下空间不足向左/向上翻，终态只算一次；最小距视口边缘 8px | 点外部、Esc、滚动列表、窗口 resize、执行菜单项后关闭 |
| 「更多」行内菜单 | 同右键菜单组件（复用同一个 ContextMenu 原语，只是触发源不同） | 同上 | 同上 |
| Toast 宿主 | `App.vue` 根级固定容器，右下角（避开状态栏：`bottom: 40px; right: 16px`），宽 `min(360px, 90vw)`，`z-index: var(--z-toast)` | 永远固定在视口内，不随抽屉移动 | 成功/信息 3.5s 自动消失（悬停暂停计时），错误 6s 且提供手动 `X` 关闭；同类连续消息合并计数（如「已下载 3 个文件」更新而非连弹 3 条） |

---

## 6. 给前端工程师的组件拆分清单

### 6.1 目录与状态组织原则
- 不强制引入 Pinia（当前 `package.json` 未安装）。`src/stores/` 下采用 **Vue 3 `reactive()` / `ref()` 模块级单例**封装为 `useXxxStore()` 函数（如 architect 决定加装 Pinia，接口签名保持不变可平替）。所有 Tauri `invoke` 调用集中在 `src/api/`（如 `src/api/cloud.ts`、`src/api/auth.ts`、`src/api/transfer.ts`），组件与 store 不直接散落裸 `invoke` 字符串，仅 `app_version` 等极简单调用可直接在 store 内封装。
- 视图状态与数据状态分离：文件数据归 `filesStore`，选中项/路径/排序/过滤词归 `uiStore`（或 `filesStore.ui`），避免弹窗关闭误重置目录缓存。
- **类型与错误解析单源**：`src/types/api.ts` **原样复制** `docs/IPC_CONTRACT.md` §2 的 TypeScript 类型块（枚举字面量如 `complete` / `queued` 与后端 serde 严格一致，禁止前端另造同名 interface）；统一错误解析复制 §1.2 的 `parseIpcError` 到 `src/utils/error.ts`，所有 `invoke` catch 分支先经它解析再决定展示表面，禁止 `String(e)` 直接弹窗（会把 `ERR_XXX:` 前缀甩给用户）。

### 6.2 `src/stores/`（或 composable 单例）职责

| 文件 / Hook | 核心状态 | 核心 actions（一句话职责） |
|---|---|---|
| `src/stores/auth.ts` — `useAuthStore()` | `loggedIn`, `accountMasked`（直接用 `AppStatus.accountMasked`）, `status`, `quota: Quota \| null`, `loginDialogOpen`, `activeLoginTab`, `loginProgress: LoginProgress \| null` | `fetchStatus()`（`get_status`）/`get_quota()`；`logout()`（`logout` 后清空文件与域缓存）；`loginWithAuth/loginWithPwd/loginWithCookie` 调 `login_with_authorization`/`login_with_password({username,password,smsCode})`/`login_with_mail_cookies({mailCookies})`；`startEmbedded/fallbackExternal/cancelLogin`；全局单例监听 `login://status` 更新 `loginProgress`（卸载 unlisten） |
| `src/stores/files.ts` — `useFilesStore()` | `domain`（默认 `personal_new`）, `cloudId`, `path`, `folderId`, `history[]/index`, `items: FileItem[]`, `loading`, `error: ParsedIpcError \| null`, `sort`, `view`, `selectedIds: Set<string>` | **computed `canWrite = loggedIn && domain === 'personal_new'`**（全站写按钮/快捷键/拖拽统一读它置灰）；`setDomain(domain, cloudId?)` 调 `list_dir`；`navigate(path, folderId?)`；`refresh()` 重调 `list_dir`；`mkdir`（`create_folder({parentPath,name})`）/`rename`（`rename_item`）/`moveCopy`（`move_items`）/`remove`（`remove_items` 走 `/recyclebin/batchTrash`）——批量接口检查 `BatchOpResult.failed` 做部分失败汇总并总是刷新 `list_dir`；`getDirectLink`（`get_download_url`/`share_download_url` 直返 string） |
| `src/stores/transfers.ts` — `useTransferStore()`（只管上传队列） | `uploadTasks: TransferTask[]`（`id, name, remotePath, transferredBytes, totalBytes, speedBps, status: queued/running/paused/completed/failed/canceled, error`）, `drawerOpen` | `enqueueUpload({localPaths, remoteDir})`；`pause/resume/cancel/retry`（`pause_transfer` 等）；`clearCompleted()` 调 `clear_completed_transfers` **后必须重调 `list_transfers()` 同步**；挂载先 `list_transfers()` 拉全量再 `listen("transfer://updated", ({task}) => 按 task.id 替换或插入)`（后端进度 500ms 节流推送，前端无需定时轮询），卸载 unlisten |
| `src/stores/downloads.ts` — `useDownloadStore()`（内建 aria2） | `tasks: DownloadTask[]`（`gid, name, out, dir, status: active/waiting/paused/complete/error/removed, progress(0..1), completedBytes, totalBytes, speedBps, errorCode, errorMessage, sourceKind, remotePath, createdAt`）, `engineStatus: DownloadEngineStatus \| null`（state: `starting/running/disconnected/error/stopped`）, `filter`(`all/active/complete/error`), `searchQuery` | 挂载先 `list_downloads()` 与 `get_download_engine_status()` 拉快照，再 `listen("download://updated", e => tasks.value = e.payload.tasks)`（**全量快照整体替换、不手动按 gid merge、不另起前端轮询**——后端已 1s multicall 有变化才推送；retry 换 gid 因此天然原子同步）与 `listen("download://status")` 更新引擎徽章与 Banner；actions 一一对应 `add_url_downloads`/`add_cloud_downloads`/`pause_download`/`resume_download`/`retry_download`/`remove_download({gid,deleteFiles:false})`/`pause_all_downloads`/`resume_all_downloads`/`restart_aria2_engine`；捕获 `ERR_ARIA2_CONNECT` 自动展示 Banner；`AddDownloadsResult` 部分失败展示 `failed` 汇总 |
| `src/stores/settings.ts` — `useSettingsStore()` | `draft: TransferSettings`（含 `downloadConcurrency` 1..32 默认4、`uploadConcurrency` 1..16 **默认2**、`defaultDownloadDir`、`maxUploadBps`、`maxDownloadBps`）, `savedSnapshot`, `isDirty` | `load()` 调 `get_transfer_settings()` 填充草稿与快照；`validatePath(path)` 调 `validate_download_dir({path})` 按 `DownloadDirValidation.valid/error/freeBytes` 展示；`save()` 合并保留 `maxUploadBps/maxDownloadBps` 后调 `set_transfer_settings({ settings: draft })`（**嵌套参数特例**），成功更新快照并 Toast 固定文案；另有 `set_download_dir({path})` 可单独改默认目录 |
| `src/stores/ui.ts` — `useUiStore()` | `activeSection`(`files/downloads/uploads/shares`，默认 `files`), `themeMode`(`system/light/dark`), `density`(`compact/comfortable/relaxed`), `sidebarCollapsed`, `contextMenu {visible,x,y,items,target}`, `toasts[]`, `activeModal` | `setSection(s)` 切换主工作区一级页面（并同步侧栏高亮）；`initTheme()` 读 localStorage 并监听系统主题；`setTheme/setDensity()` 持久化并写 DOM dataset；`toggleSidebar()`；`pushToast({type,message,action?})` 自动去重合并与定时清理；`openContextMenu()` |

### 6.3 `src/components/` SFC 清单（props / emits / 职责）

| SFC 文件路径 | 主要 Props | 主要 Emits | 一句话职责 |
|---|---|---|---|
| `src/App.vue`（根壳） | — | — | 组装 TopToolbar / Sidebar / MainWorkspace / TransferDrawer / StatusBar，并挂载全局唯一的 LoginDialog、各类业务 Modal、ContextMenu、ToastHost、DropUploadOverlay |
| `src/components/topbar/TopToolbar.vue` | `domain, cloudId, searchQuery, viewMode, density, themeMode, loggedIn, accountLabel` | `update:domain, update:cloudId, update:searchQuery, update:viewMode, update:density, update:themeMode, open-login, open-settings, mkdir, upload-files, upload-folder` | 56px 顶部栏：品牌、存储域、搜索、新建/上传、视图/密度/主题切换与账户入口 |
| `src/components/topbar/StorageDomainSelect.vue` | `modelValue: Domain, cloudId: string, domains?: DomainMeta[]` | `update:modelValue, update:cloudId` | 五档存储域下拉与非默认家庭/共享群 cloudID 参数输入 |
| `src/components/sidebar/SidebarNav.vue` | `collapsed, activeNav ('files'|'downloads'|'uploads'|'shares'), downloadActiveCount, uploadActiveCount, treeNodes, currentPath, quota` | `select-nav(key), toggle-collapse, select-tree-node, toggle-tree-node` | 232/60px 左侧栏容器：四个独立主导航（各带活动数角标）、目录树与容量卡 |
| `src/components/sidebar/DirectoryTree.vue` | `nodes: TreeNode[], currentPath: string, loadingPaths: string[], errorPaths: string[], depth?: number`（递归或扁平缩进） | `select(path), toggle(path), retry(path)` | 懒加载远程目录树，支持 WAI-ARIA 键盘 ↑↓←→ 导航与当前路径高亮 |
| `src/components/sidebar/QuotaCard.vue` | `used: number, total: number, loggedIn: boolean, compact?: boolean` | `refresh-quota` | 容量进度条、已用/剩余文字与「DPAPI 凭据加密」安全标识 |
| `src/components/file/BreadcrumbBar.vue` | `path: string, rootLabel?: string, shareLabel?: string` | `navigate(path), back, forward, up, copy-path` | 面包屑回跳、历史前进后退、返回上级、Ctrl+L 路径编辑与复制路径 |
| `src/components/file/ShareLinkBar.vue` | `link: string, password?: string, loading?: boolean, errorMsg?: string` | `update:link, update:password, submit` | 分享链接输入、自动解析 link_id#密码、提取码输入与「打开分享」 |
| `src/components/file/BatchActionBar.vue` | `count: number, readonly?: boolean` | `download, move, copy, delete, clear` | 选中 N 项时浮于列表顶部的批量操作浮动条 |
| `src/components/file/FileTable.vue` | `items, loading, error, selectedIds, sort, density, readonly, cutIds?` | `update:selectedIds, update:sort, open-item, row-contextmenu, row-hover-action, inline-rename` | 列表视图：全选/半选、列排序、36/32/40px 行、骨架/空态/错误态、行内 hover 操作与内联重命名、键盘上下导航 |
| `src/components/file/FileRow.vue`（可选拆出，行内重命名与文件名中间省略封装在此） | `item, selected, focused, renaming` | `toggle-select, open, rename-commit, rename-cancel, contextmenu` | 单行渲染（含图标、缩略小图、长名中间省略保留扩展名、内联重命名输入框） |
| `src/components/file/FileGrid.vue` | `items, loading, selectedIds, readonly` | `update:selectedIds, open-item, item-contextmenu` | 网格视图：缩略图懒加载、两行省略名称、选中描边与键盘方向键导航 |
| `src/components/file/FileTypeIcon.vue` | `name: string, isDir: boolean, size?: number`（默认 16） | — | 按扩展名映射唯一 Lucide 图标与 `--icon-*` 固有色（全站禁止 emoji 的统一出口） |
| `src/components/file/ContextMenu.vue` | `visible, x, y, items: MenuItem[]` | `select(id), close` | Teleport 到 body、自动防溢出翻转与键盘上下选择的通用右键/「更多」菜单 |
| `src/components/transfer/TransferDrawer.vue` | `tasks`（上传+下载快速镜像）, `summary, drawerOpen` | `toggle-drawer, pause, resume, retry, cancel, clear-completed, open-settings, go-downloads` | 36px 汇总栏 + 展开 320px 快速监控列表；设置入口统一 emit `open-settings` 打开全局设置模态框，不自建第二套并发框 |
| `src/components/transfer/TransferTaskRow.vue` | `task: TransferTask` | `pause, resume, retry, cancel, remove` | 底部抽屉/上传任务页复用的紧凑任务行：类型图标、进度条、字节与百分比、速度、状态徽章与操作按钮 |
| `src/components/download/DownloadManagerView.vue` | `tasks, engineStatus, engineError, filter, searchQuery, selectedGids` | `add-cloud, add-link, restart-engine, retry-connect, update:filter, update:searchQuery, pause-all, resume-all, clear-completed, task-action(action, gid), remove-task(gid), open-settings` | 独立下载管理主区页面：标题栏+引擎徽章+警示 Banner、筛选工具条与下载任务表格（含空态/加载骨架） |
| `src/components/download/DownloadTaskRow.vue` | `task: DownloadTask`（`progress` 0..1、`errorMessage` 后端中文） | `pause, resume, retry, remove` | 单下载任务行：名称+保存路径小字、已完成/总大小、进度条+出错红条与中文错误摘要、速度、五色状态徽章与按状态变化的操作按钮（行与单元格带齐 §7.2 规定的 testid 与 `data-gid`） |
| `src/components/download/AddDownloadUrlDialog.vue` | `open, defaultDir, existingUrls` | `close, confirm(urls, dir)` | 多行每行一个 URL 输入、协议/重复校验、保存目录选择与「开始下载」 |
| `src/components/download/CloudFilePickerDialog.vue` | `open` | `close, confirm(selectedItems)` | 「添加云盘文件」用的云盘目录浏览 + 文件/文件夹多选弹窗 |
| `src/components/download/RemoveDownloadTaskDialog.vue` | `open, task` | `close, confirm` | 原样展示 IPC 固定文案「仅移除下载任务记录，不会删除已下载到本地的文件；未完成的临时文件……也会保留」，无任何删文件选项 |
| `src/components/upload/UploadTasksView.vue` | `tasks, filter, searchQuery` | `upload-files, pause-all, resume-all, clear-completed, task-action, open-settings` | 独立上传任务管理页（布局与下载页对齐但数据源、筛选与操作完全独立） |
| `src/components/settings/TransferSettingsDialog.vue` | `open, initial {downloadConcurrency, uploadConcurrency, defaultDownloadDir}` | `close, saved(settings)` | 「下载与传输设置」模态框：双步进框、默认路径+浏览/校验、dirty 未保存提示与「保存并生效」一次性提交 |
| `src/components/auth/LoginDialog.vue` | `open, loggedIn, accountLabel, initialTab?` | `close, logged-in, logout` | 540px 登录主对话框：四选项卡切换、已登录横幅与退出二次确认、内嵌登录进度状态机 |
| `src/components/auth/tabs/EmbeddedLoginPane.vue` | `running, steps, message, errorMsg` | `start, cancel, fallback-external` | 内嵌窗口登录说明、三步进度提示区、「打开登录窗口」与外部浏览器兜底入口 |
| `src/components/auth/tabs/AuthImportPane.vue` | `modelValue, importing` | `update:modelValue, submit, import-legacy` | Authorization 掩码/显隐输入与「从旧版配置一键导入」 |
| `src/components/auth/tabs/PasswordLoginPane.vue` | `submitting, smsRequired, smsHint` | `submit(payload), send-sms` | 手机号/密码输入与 `SMS_REQUIRED` 触发时展开的验证码行 |
| `src/components/auth/tabs/CookieLoginPane.vue` | `submitting` | `submit(cookieText)` | mail.10086.cn Cookie 粘贴快登 |
| `src/components/modals/BaseModal.vue` | `open, title, width?, dangerConfirm?, closeOnBackdrop?` | `close` | 统一遮罩、焦点陷阱、Esc、标题栏 `X` 关闭与底部按钮槽的模态基座 |
| `src/components/modals/MkdirDialog.vue` | `open, currentPath, existingNames` | `close, confirm(name)` | 新建文件夹名称校验与确认 |
| `src/components/modals/MoveCopyDialog.vue` | `open, mode: 'move'|'copy', sources, currentDomain` | `close, confirm(targetPath)` | 远程目录树 + 手动路径目标选择器，拦截移动到自身/子目录 |
| `src/components/modals/DeleteConfirmDialog.vue` | `open, items` | `close, confirm` | 展示前 5 个文件名与总数、回收站说明与红色「移入回收站（N 项）」按钮 |
| `src/components/modals/DirectLinkDialog.vue` | `open, fileName, url, expiresInText?` | `close, copy, open-external` | 只读直链 URL 框、15 分钟有效期提示、复制链接与浏览器打开 |
| `src/components/modals/DownloadConfirmDialog.vue` | `open, files, defaultDir` | `close, confirm(targetDir, namingRule)` | 多文件下载目录确认 / 用户开启「每次询问」时的单文件保存位置确认 |
| `src/components/common/ToastHost.vue` | `toasts`（或由 uiStore 直读） | `dismiss(id), action(id)` | 根级全局通知容器（`data-testid="toast-container"`），成功/失败分色图标 |
| `src/components/common/DropUploadOverlay.vue` | `active, targetPath, disabled, disabledReason` | — | 拖入文件时整窗蓝色虚线遮罩「松开鼠标上传到：当前路径」（只读时灰色禁用态） |
| `src/components/common/StatePlaceholder.vue` | `kind: 'unauth'|'empty'|'search-empty'|'error'|'expired'|'forbidden'|'share-error', title, description, primaryText?` | `primary, secondary` | 统一承载五态中文空态/错误态图标、文案与重试按钮，杜绝页面留白 |

---

## 7. `data-testid` 命名规范与完整清单（Playwright 专用）

### 7.1 命名与动态定位规则
1. 一律使用 `kebab-case`（小写短横线），固定为语义名，**不带易变序号**。
2. 重复元素（文件行、传输任务行、Toast）使用**同一 `data-testid` + 业务属性**区分：
   - 文件行：`<tr data-testid="file-row" :data-id="item.id" :data-name="item.name">`。Playwright 定位示例：`page.getByTestId('file-row').filter({ hasText: '报告.pdf' })` 或 `page.locator('[data-testid="file-row"][data-name="报告.pdf"]')`。
   - 底部抽屉/上传任务行：`<div data-testid="transfer-task-row" :data-task-id="task.id">`。
   - 下载管理页任务行：`<tr data-testid="download-task-row" :data-gid="task.gid" :data-name="task.name">`（同时含 `data-gid` 与 `data-name`）。
   - Toast 条目：`<div data-testid="toast-item" :data-type="t.type">` 放在 `data-testid="toast-container"` 内。
3. 图标按钮的可访问名与 testid 双保险：即使纯图标也保留 `data-testid` + `aria-label`。
4. 所有主操作按钮在异步请求期间加 `data-loading="true"` 与原生 `disabled`，测试可直接断言。

### 7.2 必配 `data-testid` 清单（覆盖云盘工作台、登录、下载管理独立页与设置）

| 分组 | `data-testid` | 所在元素 | 用途（Playwright 定位说明） |
|---|---|---|---|
| 顶部与全局设置（10） | `top-toolbar` | TopToolbar 根 `<header>` | 工具栏容器 |
|  | `storage-domain-select` | 存储域下拉触发按钮 | 展开存储域菜单 |
|  | `storage-domain-option` | 每个存储域选项（`:data-value` 为域 key） | 选 personal_new / personal / family / group / share |
|  | `cloud-id-input` | cloudID 输入框 | 家庭云/共享群参数 |
|  | `search-input` | 当前目录搜索输入框 | 输入关键词过滤 |
|  | `search-clear-btn` | 搜索清空按钮 | 一键清空搜索 |
|  | `view-toggle-list` | 列表视图切换按钮 | 切到列表 |
|  | `view-toggle-grid` | 网格视图切换按钮 | 切到网格 |
|  | `settings-entry-btn` | TopToolbar 右上角全局「设置」齿轮按钮 | 打开「下载与传输设置」模态框 |
|  | `sidebar-toggle-btn` | 侧栏折叠按钮 | 测试收起/展开 |
| 侧栏与主导航（7） | `sidebar` | 左侧栏根 | 断言宽 232 或 60 |
|  | `nav-files` | 「我的文件」导航项 | 进入云盘文件页 |
|  | `nav-downloads` | 「下载管理」导航项（带活动下载角标） | 进入独立下载管理页并断言角标 |
|  | `nav-uploads` | 「上传任务」导航项（带活动上传角标） | 进入独立上传任务页 |
|  | `nav-shares` | 「分享链接」导航项 | 进入分享链接视图 |
|  | `tree-node` | 目录树节点（带 `:data-path`） | 按路径定位目录节点 |
|  | `quota-card` | 容量卡片 | 断言容量与 DPAPI 文案 |
| 登录与账户（14） | `login-entry-btn` | 右上角账户/登录入口按钮 | 打开登录对话框 |
|  | `login-dialog` | LoginDialog 根 | 断言弹窗可见 |
|  | `login-tab-embedded` | 选项卡「内嵌窗口登录（推荐）」 | 切到内嵌登录 |
|  | `login-tab-auth` | 选项卡「Authorization 导入」 | 切到 Authorization |
|  | `login-tab-password` | 选项卡「账号密码登录」 | 切到账密登录 |
|  | `login-tab-cookie` | 选项卡「邮箱 Cookie 快登」 | 切到 Cookie |
|  | `embedded-login-btn` | 「打开登录窗口」按钮 | 启动内嵌 WebView2 登录 |
|  | `embedded-fallback-btn` | 外部浏览器兜底登录小按钮 | 测试兜底入口 |
|  | `auth-input` | Authorization 掩码输入框 | 填写 Authorization |
|  | `auth-toggle-visibility-btn` | Authorization 显隐眼睛按钮 | 断言 input type 切换 |
|  | `import-legacy-btn` | 「从旧版配置一键导入」按钮 | 导入 ~/.cmcc139.json |
|  | `login-submit-btn` | 当前激活手动面板底部登录按钮 | 提交登录（任一时刻仅一个可见） |
|  | `logout-btn` | 已登录横幅退出登录按钮 | 触发退出二次确认 |
|  | `logout-confirm-btn` | 退出二次确认按钮 | 确认清除本机凭据 |
| 文件操作与面包屑（15） | `breadcrumb` | 面包屑 `<nav>` 容器 | 断言当前路径 |
|  | `breadcrumb-item` | 面包屑可点项（`:data-path`） | 点击回跳目录 |
|  | `breadcrumb-copy-btn` | 复制当前路径按钮 | 断言复制结果 |
|  | `new-folder-btn` | 「新建文件夹」按钮 | 打开新建文件夹弹窗 |
|  | `mkdir-input` | 文件夹名称输入框 | 填写名称 |
|  | `mkdir-confirm` | 新建文件夹「创建」按钮 | 提交新建 |
|  | `upload-btn` | 「上传」主按钮 | 触发上传入口 |
|  | `upload-file-option` | 上传下拉「上传文件」项 | 上传文件 |
|  | `upload-folder-option` | 上传下拉「上传文件夹」项 | 上传文件夹 |
|  | `refresh-btn` | 「刷新」按钮 | 刷新当前目录 |
|  | `share-link-input` | 分享链接输入框 | 输入分享链接/link_id |
|  | `share-link-password-input` | 提取码输入框 | 输入提取码 |
|  | `share-link-open` | 「打开分享」按钮 | 打开分享 |
|  | `batch-bar` | 批量操作浮动条 | 断言选中 N 项时出现 |
|  | `batch-delete-btn` | 批量浮动条「删除」按钮 | 触发多选删除 |
| 文件列表与右键（13） | `file-table` | 文件列表表格 | 断言列表模式 |
|  | `file-grid` | 文件网格容器 | 断言网格模式 |
|  | `file-row` | 文件/文件夹行或卡片（带 `data-id` 与 `data-name`） | 按名称/ID 定位文件 |
|  | `file-select-checkbox` | 行选择 checkbox | 勾选指定文件 |
|  | `select-all-checkbox` | 表头全选 checkbox | 全选 |
|  | `sort-name` | 名称排序按钮 | 切换名称升降序 |
|  | `sort-size` | 大小排序按钮 | 切换大小排序 |
|  | `sort-time` | 时间排序按钮 | 切换时间排序 |
|  | `download-btn` | 行内下载按钮 | 下载单文件 |
|  | `direct-link-btn` | 行内直链按钮 | 打开直链弹窗 |
|  | `row-more-btn` | 行内更多菜单按钮 | 无右键坐标打开菜单 |
|  | `context-menu` | 右键菜单根 | 断言菜单可见且不溢出 |
|  | `context-menu-item` | 菜单项（带 `:data-action`） | 按 open/rename/move/delete 等精确点击 |
| 业务弹窗（11） | `rename-input` | 行内重命名输入框 | 改名后按 Enter |
|  | `rename-confirm` | 重命名模态兜底确认按钮（模态模式下） | 确认改名 |
|  | `move-copy-input` | 移动/复制目标路径输入框 | 输入目标路径并断言防自移 |
|  | `move-copy-confirm` | 移动/复制确认按钮 | 提交移动/复制 |
|  | `delete-dialog` | 云盘删除确认弹窗 | 断言前 5 个文件名与总数 |
|  | `delete-confirm` | 红色「移入回收站（N 项）」按钮 | 确认云盘删除 |
|  | `direct-link-url` | 直链只读 URL 框 | 断言 https 链接 |
|  | `direct-link-copy` | 「复制链接」按钮 | 复制直链 |
|  | `direct-link-open` | 「在浏览器打开」按钮 | 外部浏览器打开 |
|  | `download-confirm` | 多文件下载位置「开始下载」按钮 | 确认云盘批量下载入队 |
|  | `modal-cancel-btn` | 业务模态通用「取消」按钮 | 关闭当前业务弹窗 |
| 下载管理独立页（28） | `download-manager-page` | 下载管理主区根容器 `<section>` | 断言独立下载页已打开 |
|  | `engine-status-badge` | 引擎状态徽章（`:data-status` = running/connecting/error） | 断言「引擎运行中 · aria2」等状态 |
|  | `restart-engine-btn` | 标题栏「重启引擎」按钮 | 重启 aria2 引擎 |
|  | `aria2-error-banner` | aria2 连接失败持久警示 Banner（`role="alert"`） | 引擎异常时持续可见，含原因摘要 |
|  | `banner-restart-engine-btn` | Banner 内「重启 aria2 引擎」按钮 | 在 Banner 中重启引擎 |
|  | `banner-retry-connect-btn` | Banner 内「重试连接」按钮 | 重新握手连接引擎 |
|  | `add-cloud-download-btn` | 「添加云盘文件」按钮 | 打开云盘文件选择弹窗 |
|  | `add-link-btn` | 「添加链接任务」主按钮 | 打开 URL 下载弹窗 |
|  | `download-url-input` | URL 多行输入框 `<textarea>` | 每行输入一个 http(s) URL |
|  | `url-validation-hint` | URL 校验提示文本（识别数/非法行/重复提示） | 断言非法行号与去重提示 |
|  | `download-save-dir-input` | URL 下载保存目录输入框 | 指定本次保存目录 |
|  | `download-save-dir-browse` | URL 下载「浏览…」按钮 | 原生目录选择 |
|  | `add-download-confirm-btn` | 「开始下载」确认按钮 | 提交批量 URL 下载 |
|  | `download-search-input` | 下载任务名搜索框 | 过滤任务名 |
|  | `download-filter` | 筛选分段控件容器（子按钮带 `data-filter="all|active|complete|error"`） | 切换全部/下载中/已完成/异常 |
|  | `download-task-row` | 下载任务行 `<tr>`（带 `:data-gid` 与 `:data-name`） | 按 gid 或名称精确定位行 |
|  | `download-task-name` | 名称单元格容器（含文件名与保存路径小字） | 断言任务名与路径 |
|  | `download-task-size` | 大小单元格容器 | 断言「已完成 / 总大小」文本 |
|  | `download-task-progress` | 进度单元格容器 | 断言百分比与进度条宽度 |
|  | `download-task-speed` | 速度单元格容器 | 活动态为速度、非活动态为 — |
|  | `download-task-status` | 状态徽章容器（带 `:data-status`） | 断言五色状态徽章文本与 data-status |
|  | `download-task-pause-btn` | 任务行「暂停」按钮（带 `:data-gid`） | 暂停指定下载任务 |
|  | `download-task-resume-btn` | 任务行「恢复」按钮（带 `:data-gid`） | 恢复暂停任务 |
|  | `download-task-retry-btn` | 任务行「重试」按钮（带 `:data-gid`） | 重试出错任务 |
|  | `download-task-delete-btn` | 任务行「删除」按钮（带 `:data-gid`） | 打开移除下载任务确认弹窗 |
|  | `download-remove-confirm-btn` | 移除任务确认弹窗主按钮 | 确认移除并断言本地文件未删 |
|  | `download-settings-btn` | 下载页工具条右侧「设置」按钮 | 打开下载与传输设置弹窗 |
|  | `upload-tasks-page` | 上传任务主区根容器 | 断言独立上传页打开且与下载页区分 |
| 传输抽屉与设置弹窗（20） | `transfer-summary-bar` | 底部常驻汇总栏 | 断言上传/下载摘要 |
|  | `transfer-drawer-toggle` | 传输抽屉展开/收起开关 | 展开/收起底部面板 |
|  | `transfer-panel` | 底部展开任务面板 | 断言高度与可见性 |
|  | `transfer-task-row` | 底部抽屉任务行（`:data-task-id`） | 定位快速监控行 |
|  | `task-pause-btn` | 底部抽屉/上传页行暂停继续按钮 | 暂停/继续上传或快速任务 |
|  | `task-cancel-btn` | 底部抽屉任务取消按钮 | 取消任务 |
|  | `clear-completed-btn` | 清除已完成记录按钮（底部/上传/下载页内若复用可加 data-scope） | 清除已完成记录 |
|  | `go-download-manager` | 汇总栏「查看全部下载」链接 | 跳转到下载管理页 |
|  | `transfer-settings-btn` | 底部传输抽屉「设置」按钮 | 打开全局传输设置弹窗 |
|  | `download-concurrency-input` | 下载并发数字输入框（1–32） | 断言步进与直接输入 |
|  | `upload-concurrency-input` | 上传并发数字输入框（1–16） | 断言独立于下载并发 |
|  | `default-download-path-input` | 默认下载路径输入框 | 修改默认路径并触发 dirty |
|  | `browse-download-dir-btn` | 「浏览…」目录选择按钮 | 原生目录对话框选路径 |
|  | `validate-path-btn` | 「校验路径」按钮 | 手动触发路径可写性与空间检查 |
|  | `path-validation-msg` | 路径校验结果提示行 | 断言绿字剩余空间或红字失败原因 |
|  | `settings-unsaved-badge` | 「未保存的更改」标签 | 未保存时可见、保存后消失 |
|  | `settings-cancel-btn` | 设置弹窗「取消」按钮 | 未保存时触发放弃确认 |
|  | `save-settings-btn` | 「保存并生效」主按钮 | 保存后断言 Toast「下载/上传并发与保存路径已保存并生效」 |
|  | `toast-container` | 全局 Toast 根容器 | 通知宿主存在 |
|  | `toast-item` | 单条 Toast（带 `:data-type`） | 断言成功/失败中文文案 |

> **共 118 个唯一固定 `data-testid`（脚本去重实测一致）**。动态行/节点通过 `data-gid` / `data-name` / `data-id` / `data-task-id` / `data-path` / `data-action` / `data-filter` 属性精确定位，Playwright 示例：`page.locator('[data-testid="download-task-row"][data-name="示例.zip"]')` 或 `page.getByTestId('download-task-row').filter({ hasText: '示例.zip' })`。

---

## 8. 前端 IPC 对接硬边界（与 `docs/IPC_CONTRACT.md` 冻结契约逐条对齐）

> 本节是设计师写给前端/测试的「防踩坑红线」，命令参数、字段名、事件名均以 `docs/IPC_CONTRACT.md` 为准，UI 文案与本文件其它章节冲突时以本节对齐后的条款为准。

### 8.1 参数序列化与空值
- 所有 `invoke` 参数**平铺 camelCase**（如 `create_folder({ parentPath, name })`、`remove_items({ paths })`、`add_url_downloads({ urls, dir })`、`retry_download({ gid })`），**不要包一层 `req`**。
- **唯一嵌套特例**：`set_transfer_settings({ settings: TransferSettings })`（注意内部字段也是 camelCase，如 `defaultDownloadDir`、`maxUploadBps`）。
- 可空字段为 `null`：渲染前判空（`item.path ?? ''`、`task.errorCode`、`task.remotePath`、`status.quota`、`AppStatus.authExpiresAtMs`），禁止模板里直接 `null.toFixed()`。

### 8.2 错误解析与展示表面映射（统一用 `src/utils/error.ts` 的 `parseIpcError`）
`catch (e)` 拿到的 `e` 是字符串 `"ERR_<CODE>:<中文>"`，展示文案取 `parseIpcError(e).message`（已去掉前缀），`code` 决定展示在哪里：

| 错误 `code`（`SMS_REQUIRED` 特例） | 主展示位置（内嵌 vs Toast） | UI 联动 |
|---|---|---|
| `SMS_REQUIRED`（`e.startsWith('SMS_REQUIRED:')`） | 账密页短信行上方琥珀色提示条（不弹红错误 Toast） | 展开 `smsCode` 输入框并自动聚焦，暂存内存 username/password/riskCode，重提 `login_with_password({ username, password, smsCode })` |
| `ERR_PATH_INVALID` / `ERR_PATH_NOT_WRITABLE` / `ERR_SETTINGS_INVALID` | **表单内嵌红字**（`path-validation-msg` 或对应输入框下）为主 | 设置弹窗不关闭、不保存旧值；若从下载启动触发则附带一条失败 Toast |
| `ERR_TASK_START_FAILED` | 「添加链接任务」弹窗内红字 + 失败 Toast 双反馈 | 弹窗保留 URL 与目录不关闭；若因引擎断连引起同时亮 Banner |
| `ERR_ARIA2_CONNECT` | **下载页持久红色 Banner**（`aria2-error-banner`）+ 醒目重启按钮 | 引擎徽章置 `error`、高亮「重启引擎」；仅 Toast 一闪而过算不合格 |
| `ERR_AUTH` / `ERR_AUTH_EXPIRED` / `ERR_AUTH_COOKIE` | 登录对话框对应选项卡内嵌红字；若浏览中凭证过期则用主区「登录状态已过期」五态页 | 引导重新登录（`login` 失败不破坏原有有效会话由后端保证） |
| `ERR_TASK_STATE`（如对 error 任务点恢复） | 轻量信息/警告 Toast | 引导用户点击行内「重试」（设计上 error 行本就不该出现恢复按钮） |
| `ERR_UNSUPPORTED` | 警告 Toast（兜底防线） | 正常情况非 `personal_new` 域写按钮早已 `disabled` + tooltip，不会让用户点到这条 |
| `ERR_BROWSER_NOT_FOUND` / `ERR_BROWSER_EARLY_EXIT` | 内嵌登录进度区失败提示 + 「重试」 | 提示安装/修复 Edge 或 Chrome，或改用内嵌/Authorization 方式 |
| `ERR_CONFIG` / `ERR_NOT_FOUND`（导入旧配置时） | Authorization 页导入按钮下方红字 | 引导手动粘贴，不清空输入 |
| `ERR_API` / `ERR_NETWORK` / `ERR_NOT_FOUND`（目录加载） | 主工作区「加载失败」空态页（保留「重新加载」按钮）+ 必要时 Toast | 失败时**保留上次已加载的行数据**（若是局部刷新失败，用列表顶部一条紧凑红字横条提示而不清空表格） |

### 8.3 事件订阅与数据合并规则（Tauri `listen`，必须在 `onUnmounted` 调用返回的 `unlisten`）
| 事件名 | Payload | 前端更新方式（写死，勿混用） |
|---|---|---|
| `transfer://updated` | `{ task: TransferTask }` | **上传单任务增量**：按 `task.id` 在 `uploadTasks` 中替换或插入；首次挂载与 `clear_completed_transfers` 成功后调 `list_transfers()` 拉全量。**前端不再定时轮询上传列表** |
| `download://updated` | `{ tasks: DownloadTask[] }` | **aria2 下载全量快照**：直接整体替换数组（按后端顺序 `createdAt` 倒序），不按 gid 手动 merge（重试换新 gid、删除移除行都在同一快照原子完成）。**后端已 1s 轮询且变化才推送，前端严禁再写 `setInterval(list_downloads)`** |
| `download://status` | `DownloadEngineStatus` | 整体替换 `engineStatus`，驱动引擎徽章、「重启引擎」高亮与 `aria2-error-banner` 显隐；`state === 'running'` 时自动收起 Banner |
| `login://status` | `LoginProgress` | 替换 `loginProgress` 驱动登录四步文案与进度区；`done && !running` 调 `get_status()` 并关闭登录框；`!running && !done` 处理失败/取消 |
| `native-drop` | `{ paths: string[] }` | 全局只监听一次（`App.vue`）：已登录且 `domain === 'personal_new'` 时调 `enqueue_upload({ localPaths: paths, remoteDir: currentPath })`，否则 Toast 只读提示。HTML5 drop 不触发，不重复监听 HTML5 |

### 8.4 存储域权限矩阵（按钮置灰与 tooltip 统一标准）
| 能力 | `personal_new` | `personal` / `family` / `group` | `share`（分享链接） |
|---|---|---|---|
| 浏览目录 / 搜索 / 复制路径 | 支持 | 支持 | 支持 |
| 文件下载（入 aria2）/ 复制直链 | 支持 | 支持（`get_download_url` / `share_download_url` 返回完整 string） | 支持（`share_download_url`，需登录态） |
| 新建文件夹 / 重命名 / 移动 / 复制到 / 移入回收站 | 支持 | 禁用（全部 disabled） + `title="该写操作目前仅支持个人云新版（personal_new）"` | 禁用（disabled）（只读） |
| 上传文件/文件夹 / 拖拽上传（`enqueue_upload`） | 支持 | 禁用（按钮 disabled） + 拖拽遮罩灰禁态提示 | 禁用（disabled） |

> 补充：`BatchOpResult`（`move_items`、`remove_items`）只要返回 `Ok` 就**总是刷新 `list_dir`**（后端已清目录缓存）；`failed.length > 0` 时必须展示失败条数与逐项中文原因（`TaskFailure.error` 经 `parseIpcError` 去前缀）。

### 8.5 窗口隔离与插件权限边界
- 本 Web UI 运行在 **label 为 `main` 的主窗**，只有 `main` 配了 `dialog`（`open`/`save`）、`clipboard-write-text`、`notification` 等权限，上述插件 JS API 只在主窗 UI 中调用。
- **内嵌登录窗 label 为 `login`，加载远程 URL `https://yun.139.com/`，无任何本地插件权限**。前端绝不能尝试往登录窗注入脚本去调剪贴板/对话框插件，也不能用 `main` 的 DOM 去接管登录窗内的输入——登录态捕获全部由 Rust 侧完成后通过 `login://status` 推送结果。
- 本地已下载文件「打开所在文件夹」统一调后端命令 `open_local_path({ path: 文件完整路径 })`（后端用 `explorer /select` 定位选中文件，**不要直接执行下载下来的 `.exe`**），不要用 `opener` 直接打开本地可执行文件。
- 系统通知（如下载完成）：先 `isPermissionGranted()`，未授予调 `requestPermission()`，获准后才 `sendNotification({ title: '139PanNext', body: '下载已完成：xxx' })`，不强制弹权限请求打断用户首次操作。

**前端实现自查红线**：
- 关闭按钮禁止使用叉号文本字符（如 U+2715），一律渲染 `<X :size="16" />` 组件。
- 禁止列表空态只显示「暂无数据」四个字而不给操作按钮（按 §4.1 五态文案表执行）。
- 禁止在 `<style scoped>` 里写新的 hex 颜色（全部来自 `tokens.css` 变量）。
