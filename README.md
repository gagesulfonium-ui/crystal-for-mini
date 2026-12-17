# crystal for mini

**开发平台：dsh** · **Rewrite in Rust** · Windows x64 · [MIT](LICENSE) · 简体中文 / English

用鼠标转动一块岩盐晶胞，量一段 Na–Cl 距离，再从同一份结构计算粉末衍射图。crystal for mini 把结构浏览、几何测量和衍射分析放在同一个桌面窗口中，内置 263 份晶体结构，可离线使用。

**[下载 Windows x64 便携包](https://github.com/gagesulfonium-ui/crystal-for-mini/releases/download/v1.0.0/crystal-for-mini-v1.0.0-win64.zip)** · [版本说明与校验文件](https://github.com/gagesulfonium-ui/crystal-for-mini/releases/tag/v1.0.0) · [源码构建](#build) · [English](#english-summary)

![岩盐晶胞与结构参数面板](screenshots/01-overview.png)

## 第一次使用

将便携包完整解压到自己控制的目录，运行 `crystal-for-mini.exe`。按 `Ctrl+L` 打开晶体库，搜索“岩盐”或 `Halite`。也可以按 `Ctrl+O` 打开随包提供的 [halite.cif](samples/halite.cif)。

| 想做什么 | 操作 | 可以观察到什么 |
| --- | --- | --- |
| 看清晶胞边界 | 左键拖动旋转，滚轮缩放，右键拖动平移。按 `C` 切换线框，`F` 适应窗口 | 顶点、棱心和面心的原子由邻近晶胞共享 |
| 测量最近邻距离 | 按 `M` 进入测量，依次选中相邻的紫色 Na 与绿色 Cl | 示例的晶格常数约为 5.6401 Å，最近邻距离约为 2.820 Å |
| 对照粉末衍射峰 | 打开「分析」中的 PXRD，选择 Cu Kα，查看峰表 | (200) 峰的 2θ 约为 31.7°，晶面间距约为 2.820 Å |
| 观察四面体 | 打开 [spinel.cif](samples/spinel.cif)，在「多面体」中显示 Mg 的配位环境 | 对照 Mg 周围氧原子的位置与多面体的顶点 |

**为什么窗口中能数到 27 个球，晶胞统计却显示 8 个原子？** 完整晶胞会把边界上的等价位置都画出来。立方晶胞的八个顶点各计 1/8，十二个棱心各计 1/4，六个面心各计 1/2，再加一个体心，合计 8 个原子，即 4 个 NaCl 化学式单位。

## 为什么做 mini

这个项目在 **dsh** 上将 crystal++ 1.7.0 的科学内核用 Rust 重写。目标是让一台普通 Windows 电脑也能方便地打开结构、演示配位关系、做简单测量。图形界面通过 egui 和 OpenGL 显示，交互视口以 CPU 投影后分层绘制，导出 PNG 时使用独立的软件光栅化器。不同硬件的负载会有所不同。

需要精细图像时，可使用 2× 导出。交互窗口和导出图像采用不同绘制方式，边缘与光照可能有差异。程序不包含原版完整的 GPU 后处理管线。

---

## 一、项目简介

**crystal for mini** 是对 Windows 晶体学工作站 **crystal++ 1.7.0**（C++20 / Win32 / OpenGL 4.6，约 3.1 万行 C++）的完整 Rust 重构。原版功能覆盖 CIF/XYZ/VESTA/POSCAR/PDB 解析、530 个 Hall 设置 / 230 个空间群的对称性展开、化学成键、周期网络拓扑、PXRD/RDF/SAED/晶面分析、配位多面体、结构编辑与 263 个内置晶体结构。重构版保留这些科学能力，并彻底替换了原版的实现栈：

- **科学内核**：`crystal-core`，零第三方依赖、纯安全 Rust，逐函数移植并用原版 C++ 测试和 263 个结构库回归。
- **桌面界面**：`eframe 0.31.1`（egui/glow）即时模式界面，9 个功能模块、263 项晶体库、中英双语、50 步撤销/重做。
- **视口与导出**：CPU 投影 + 2D 分层绘制（交互视口），以及确定性软件光栅化器（PNG 导出 / CLI 截图）。不再手写 WGL 函数表、OpenGL 管线、GDI+ 字形缓存或 WIC 编码器。
- **安全与稳健**：`#![forbid(unsafe_code)]`（两个 crate 根）、无网络、无外部进程、无脚本引擎、无自动旁路文件加载；全部解析器都有显式上限，全部导出写入采用临时文件 + 原子替换。

> **为什么叫 "mini"？**  
> 它指**轻量、便携、单文件**：一个约 8 MB 的 exe 内嵌全部 263 个结构、示例与科学内核，无需安装、无需运行时数据目录。科学内核的对照范围见原版测试与 263 项库记录（见[验证报告](docs/VERIFICATION.md)）。

---

## 二、版本与验证

公开版重新映射了编译路径，并清理了三份 CIF 的非结构元数据。下表的原版对照、审计和窗口测试来自开发期记录。公开版另行运行了 Release 测试，详见[版本说明](RELEASE.md)。

| 项目 | 结果 |
| --- | --- |
| 产品与版本 | **crystal for mini v1.0.0** |
| 原版基线 | crystal++ 1.7.0（C++20 / OpenGL 4.6，`source/crystalpp-1.7.0`） |
| 实现语言 | Rust 1.100.1（MSVC x64 工具链），`#![forbid(unsafe_code)]` |
| 内置结构库 | **263** 个 CIF，编译期嵌入（`include_dir!`） |
| C++ 基线测试复现 | **21 / 21** 条断言由 Rust 测试 + CLI 逐一复现 |
| 库语料对拍 | 263 / 263 解析成功；与 C++ 原始解析结果 263 行 **0 差异** |
| 最终测试（优化后） | **255 passed / 0 failed / 3 ignored**（debug 与 release 相同；0 编译器 warning；`cargo clippy` 0 deny errors） |
| 公开版 EXE | 8,193,024 字节，SHA-256 `e2570ab5ca1d17f870f5f71e6a213a9490cb971cd134669b21e7370322a10494` |
| 安全审计 | 原版 44 项发现（0 Critical / 0 High / 11 Medium）；Rust 复核 **PASS**（0 阻塞 / 0 High / 0 Medium 未闭合） |
| `unsafe` 代码 | **0**（两个 crate 根均 `forbid(unsafe_code)`） |
| 网络 / 进程 / 脚本 | 运行时**无网络**、**无进程启动**、**无脚本引擎** |
| 优化轮次 | 3 轮（数据安全与交互 → 渲染/内核性能 → 安全加固），详见 [docs/OPTIMIZATION_ROUNDS.md](docs/OPTIMIZATION_ROUNDS.md) |
| 验证结论 | 最终 `cargo test --workspace` 全绿；release 构建 0 warning；真实窗口 smoke `SMOKE OK`；详见 [docs/VERIFICATION.md](docs/VERIFICATION.md) |

---

## 三、功能

### 3.1 晶体学内核（与原版逐项对齐）

| 模块 | 能力 |
| --- | --- |
| **结构解析** | CIF / XYZ / VESTA / POSCAR / PDB 读取；CIF / XYZ / POSCAR / PDB 写出；CIF 支持 loop、`5.640(2)` 不确定度、引号、多数据块选择、部分占有率合并、无序基团；原子/晶胞编辑后 CIF 自动按 **P1** 导出 |
| **空间群与对称性** | **530** 个 Hall 设置 / **230** 个空间群 / **7388** 条对称操作；H-M 符号（短/全）、Hall 符号、IT 编号、`:1/:2/:H` 原点选择、`(R)` 设定；显式对称操作优先；符号或编号缺省时从数据库补全 |
| **化学成键** | Cordero 共价半径、Shannon 离子半径窗口、配位饱和（价态限制）、金属-金属排斥、含氧阴离子规则、无序组排斥、氢键；任意三斜晶胞的精确周期 shift 搜索；手动增删键 API |
| **周期网络拓扑** | 周期键图的平移族与独立三维网计数（HNF）、1–5 壳层配位数、最短环搜索与高亮；`.clnet` 连接表读写；内置金刚石（1 网 / 6 元环）、cg-N（10 元环）、**七重互穿（7 网）**、**五重互穿（5 网）** 示例 |
| **衍射与分析** | PXRD（Cromer-Mann 因子、Lorentz-极化校正、Pseudo-Voigt 峰形、Cu/Mo/Co/Cr/同步辐射源、CSV 导出）；RDF g(r)；SAED 选区电子衍射；Miller 晶面 d 值/夹角/超胞裁剪网格；晶系、密度、堆积率、二面角；配位多面体的 Baur 畸变指数、Hoppe ECoN、体积、形状分类、Wyckoff 位点多重度 |
| **结构变换** | 原子位置/元素/占有率编辑、增删原子、晶胞参数编辑、P1 超胞、50 步撤销/重做、超胞显示 1–8×、完整晶胞边界复制 |
| **元素数据** | 118 元素：中英文名、CPK/Jmol 颜色、共价半径、范德华半径、原子量、电负性、宝石光学参数 |

科学内核的 API 与关键指标（如 NaCl 最强峰 31.70° / d=2.820 Å、系统消光、金红石 Ti=6/O=3、刚玉 Al=6、尖晶石 56 原子 / 128 键、七重/五重互穿等）全部与 C++ 基线一致，逐条证据见 [docs/VERIFICATION.md](docs/VERIFICATION.md) 第 3 节。

### 3.2 界面与工作流

- **9 个模块**：结构、原子、化学键、晶胞、多面体、分析、渲染、性能、设置；左侧图标栏切换，面板可滚动、可折叠、可拖动调宽。
- **分析子页**：测量（距离/角度）、拓扑、PXRD、RDF、SAED、晶面、配位统计；内置拓扑示例一键加载。
- **263 项晶体库**：搜索名称/化学式/空间群/COD；点击即加载；全部数据编译期内嵌，无运行期路径拼接。
- **编辑与历史**：双击/点击选择原子，`F2` 编辑原子，`Ctrl+E` 编辑晶胞，原子面板增删原子；50 步撤销/重做；标题栏 `*` 表示未保存。
- **防数据丢失**：有未保存修改时关闭窗口、打开新文件、加载晶体库、拖入文件或切换拓扑示例，都会弹出 **保存 CIF… / 放弃修改 / 取消** 确认框。
- **拖放**：把结构文件拖入窗口即可打开（仅接受本地普通文件，经过完整校验与资源上限）。
- **测量**：点击原子量距离/角度，视口显示端点标记与数值，结果列表可复制。
- **性能**：实时帧率/帧时间、场景原子/键/多面体数量、构建耗时；性能数据全部来自真实帧统计。
- **导出**：PNG 1×/2×（确定性 CPU 软件渲染，支持透明背景、超采样）、CIF、XYZ；PXRD CSV。
- **双语与设置**：中文/English 即时切换；设置保存在 `%APPDATA%\crystal-for-mini\settings.json`，损坏/超大文件安全回退；退出捕获模式不写设置。
- **键盘**：`R/F` 适应、`Home` 重置、`1–6` 轴向视图、`0` 等轴测、`T` 样式循环、`P` 正交、`B` 键、`C` 晶胞、`H` 标签、`L` 中英切换、`M` 测量、`F2` 编辑、`Ctrl+E` 晶胞、`Ctrl+Z/Y` 撤销/重做、`Ctrl+O` 打开、`Ctrl+L` 晶体库、`F1` 帮助、`G` 图例、`Tab` 折叠面板、`Esc` 取消。

### 3.3 截图

| | |
| --- | --- |
| ![Halite](screenshots/02-halite.png) | ![Quartz 2×2×2](screenshots/03-quartz-2x2x2.png) |
| NaCl 岩盐 · 球棍 + 晶胞线框（软件渲染，1600×1000） | α-石英 2×2×2 超胞（软件渲染） |
| ![Spinel polyhedra](screenshots/04-spinel-polyhedra.png) | ![Topology](screenshots/05-topology7.png) |
| 尖晶石 MgAl₂O₄ 配位多面体 | 七重互穿网络（7 个独立网，金色为最短 6 元环） |
| ![UI polyhedra](screenshots/06-ui-spinel-polyhedra.png) | ![UI PXRD](screenshots/08-ui-pxrd.png) |
| 多面体面板：ECoN / 体积 / 形状统计 | PXRD 面板：最强峰表 + 曲线 |
| ![UI library](screenshots/09-ui-library.png) | ![UI guard](screenshots/12-ui-guard.png) |
| 263 项内嵌晶体库 | 未保存修改确认（数据安全） |

> 本页截图来自开发期验证版本，命令与哈希见 [docs/VERIFICATION.md](docs/VERIFICATION.md)。`screenshots/05-topology7.png` 是软件渲染图；完整界面截图见 `screenshots/`。

---

## 四、构建与运行

### 下载与校验

适用于 Windows 10/11 x64。请从 [GitHub Releases](https://github.com/gagesulfonium-ui/crystal-for-mini/releases/tag/v1.0.0) 获取便携 ZIP 和 `SHA256SUMS.txt`。也可单独下载已内嵌晶体库的 EXE。完整 ZIP 额外包含示例、截图和许可证。程序未做代码签名。

在下载目录用 PowerShell 计算文件摘要，与校验清单中同名文件的值比较。校验不一致时请勿运行。

```powershell
Get-FileHash -Algorithm SHA256 .\crystal-for-mini-v1.0.0-win64.zip
```

**启动时多出一个黑色窗口？** v1.0.0 的图形界面与命令行共用一个控制台程序。从资源管理器双击时，Windows 会为它创建控制台。请从主窗口退出，以便程序提示保存修改。

<a id="build"></a>
### 从源码构建

使用 Windows x64 的 Rust 稳定版 MSVC 工具链、Visual Studio C++ Build Tools 与 Windows SDK。解压源码或克隆仓库后，从含有 `Cargo.lock` 的根目录运行以下命令。项目自带空间群表和示例，普通构建无需原版 C++ 目录。

```powershell
cargo build --release --locked -j 2
cargo test --release --locked --workspace -j 2
.\target\release\crystal-for-mini.exe --diagnose .\samples\halite.cif
.\target\release\crystal-for-mini.exe
```

`-j 2` 限制并行构建任务数。依赖已缓存时可将 `--locked` 换为 `--frozen` 离线构建。只修改科学内核时可先用 `cargo test --locked -p crystal-core`。自行分发前请检查编译产物是否包含本机路径。

`cargo` 不在 PATH 时可使用 `%USERPROFILE%\.cargo\bin\cargo.exe`。`crystal-core` 无第三方依赖；`crystal-for-mini` 仅依赖 `eframe`、`image`、`rfd`、`serde`、`serde_json`、`include_dir`，版本全部固定在 `Cargo.lock`。首次构建需要 Cargo 访问 crates.io（或本地缓存）。

### 命令行

```text
crystal-for-mini [options] [file.cif|file.xyz|file.vesta|file.vasp|file.pdb]

  --scene <file>            打开结构（也可作为位置参数）
  --screenshot <png>        软件渲染 PNG 并退出（确定性）
  --shot-ui                 与 --screenshot 合用：抓取真实窗口界面（失败时回退到软件渲染）
  --size <WxH>              截图尺寸（默认 1600x1000）或窗口逻辑尺寸（默认 1440x900）
  --supercell <NxNxN>       1–8 超胞，例如 2x2x2
  --style ball|fill|poly    球棍 / 空间填充 / 多面体
  --polyhedra on|off        构建配位多面体
  --boundary on|off         显示跨晶胞边界的配位原子
  --bg <0..4>               背景：obsidian / paper / sapphire / gallery / parchment
  --transparent             透明背景 PNG（软件渲染）
  --tab <name>              初始面板：structure|atoms|bonds|cell|polyhedra|analysis|render|performance|settings
  --demo <name>             截图/QA 用真实分析视图：xrd|rdf|saed|topology|topology7|topology5|
                            measure|angle|lattice|polyhedra|coordination|cell|dirty|guard
  --library                 启动时打开晶体库
  --list-library            列出内嵌的 263 个结构并退出
  --diagnose <file>         解析结构、打印诊断并退出
  --smoke-test              打开真实窗口跑若干帧，抓取界面截图，打印 SMOKE OK 后退出
  --lang zh|en              界面语言（与设置独立，仅本次运行）
  --version                 打印 "crystal for mini 1.0.0"
  --help                    显示帮助
```

在便携包解压目录试用以下命令。

```powershell
# 便携包/源码仓库均附带 samples\（halite、quartz、spinel、anglesite 与拓扑示例）
.\crystal-for-mini.exe --scene samples\quartz.cif
.\crystal-for-mini.exe --scene samples\quartz.cif --supercell 2x2x2
.\crystal-for-mini.exe --scene samples\halite.cif --screenshot out.png
.\crystal-for-mini.exe --shot-ui --scene samples\halite.cif --demo xrd --tab analysis --screenshot pxrd.png
.\crystal-for-mini.exe --smoke-test --scene samples\halite.cif --screenshot ui.png
.\crystal-for-mini.exe --diagnose samples\spinel.cif
```

> 内嵌的 263 项晶体库通过界面“晶体库”打开；`--scene` 接受磁盘上的结构文件。`samples\` 只是便于命令行试用的 4 个结构副本。  
> 与 C++ 原版不同，v1.0.0 **不提供** `--script` 自动化脚本、`--bench`、`--capture-window`。这是有意的安全取舍：原版 `--script` 可把脚本中的任意文件名拼进输出目录（路径逃逸，见审计 FS-02），新版本不移植该攻击面。

---

## 五、安全

### 5.1 审计与复核结论

| 文档 | 结论 |
| --- | --- |
| [docs/SECURITY_AUDIT.md](docs/SECURITY_AUDIT.md) | 对原版 C++ 1.7.0 的本地静态审计：**44 项发现**，0 Critical / 0 High / 11 Medium / 21 Low / 12 Info。Medium 集中在资源耗尽（CIF 放大、对称操作去重 O(n²)、PXRD 工作量、512 MB 读取 + 多次回退、切片预算）、字形缓存悬垂指针、库索引路径逃逸、脚本路径逃逸、`.clnet` 旁路自动加载、裸名加载 `opengl32.dll`；另有崩溃处理器在异常过滤器中分配内存等问题。 |
| [docs/SECURITY_RUST_REVIEW.md](docs/SECURITY_RUST_REVIEW.md) | 对 Rust 实现的独立复核（含对抗样本、CLI、依赖与运行期探针）：**PASS**，0 阻塞 / 0 High / 0 Medium 未闭合。所有 C++ Medium 发现均已关闭或缩减为已记录的低风险/平台残余；1.0.0 发布前又完成了一轮低风险加固（`forbid(unsafe_code)`、PXRD 切片预算前置检查、设置/PNG/CSV/UI 截图原子写入、崩溃日志与帧级 `catch_unwind`）。 |
| [docs/VERIFICATION.md](docs/VERIFICATION.md) | 最终验证报告：测试、C++ 基线复现、263 项库对拍、CLI、截图、安全加固复测。 |

### 5.2 安全设计清单

- **内存安全**：`crystal-core` 与 `crystal-for-mini` 均在 crate 根声明 `#![forbid(unsafe_code)]`；无第三方原生解析器（GDI+ / WIC / DbgHelp / 自写 WGL 全部移除）；`crystal-core` 零依赖。
- **输入不可信**：
  - 文件读取硬上限 **64 MiB**（`metadata` + `Read::take(cap+1)`，不信任 `len()`）；UTF-8/UTF-16 严格/有损处理，非法字节不 panic。
  - CIF token/loop/block/symop 数量上限（2,000,000 tokens；单 token 64 KiB；256 blocks；256 loop headers；1,000,000 loop values；**2048** 对称操作）；`max_sites`（默认 100,000，硬上限）在扩容前生效；展开原子数硬上限 400,000。
  - 对称操作去重改为哈希分桶 + 精确校验，避免 O(n²)。
  - 所有数值经有限性检查；NaN/Inf 坐标、占有率、晶胞参数被拒绝或钳制；元数据在解析时截断（标题/化学式 200 字符、标签 64、注释/警告 2000）。
- **资源预算**：PXRD 120M scatterer 评估预算（按 h 切片前置检查，不再超时数秒）、SAED 60M、RDF 采样上限、拓扑 500k 边、场景 2M 原子/1.5M 键、多面体 4000、超胞 1–8× 等；部分计算超出预算时会返回 `truncated` 标记。处理异常结构仍可能消耗较多内存和时间。
- **路径与文件**：263 项库数据编译期内嵌，不进行运行期路径拼接；库索引文件名白名单校验（纯 `.cif` 基名，拒绝分隔符、`..`、盘符、UNC、控制字符、Windows 保留设备名）；无 `.clnet` 旁路自动加载；无脚本引擎；导出路径只来自显式文件对话框/CLI 参数；CIF/XYZ/POSCAR/PDB/CSV/PNG/设置/UI 截图均为**同目录临时文件 + `sync_all` + 原子替换**，失败不破坏旧文件；设置只写 `%APPDATA%\crystal-for-mini\`。
- **无网络 / 无进程 / 无动态加载**：应用代码不 import 网络、进程、`LoadLibrary`、`libloading`、`eval` 之类 API；无 `--script`；没有超链接控件（`webbrowser` 仅作为 `egui-winit` 的传递依赖被链接，**无任何调用点**，已在复核中确认）。
- **诊断与崩溃**：移除原版在异常过滤器中调用 DbgHelp 的处理器；改为 panic hook（stderr + 大小受限的 `%APPDATA%\crystal-for-mini\panic.log`）与 eframe 帧级 `catch_unwind`，把 panic 转为界面错误横幅而不是进程崩溃。
- **依赖策略**：直接依赖仅 `eframe`、`image`、`rfd`、`serde`、`serde_json`、`include_dir`（`crystal-core` 为 0）；`Cargo.lock` 固定全部版本；未使用 `tokio` / `reqwest` / `wgpu` / `async-process` 等。首次依赖由 crates.io 获取，未打开任何来历不明的网站，也未下载/执行非官方二进制（Rust 工具链由官方 `rustup-init.exe` 安装并用官方 SHA-256 校验）。

### 5.3 残余风险（如实披露）

1. **`opengl32.dll` 加载路径**：`eframe`/`glow`/`glutin` 仍会静态导入或在运行期加载系统 `opengl32.dll`/`libEGL.dll`，其中 `libEGL` 的搜索路径包含应用目录（这是依赖栈的行为，应用代码无法在不引入 `unsafe` 的前提下改变；`SetDefaultDllDirectories` 也来不及影响静态导入）。因此便携包**不要放在他人可写或不受信任的目录**（如公共下载目录）运行；如需系统级部署，建议安装到 `Program Files` 等受保护目录。CLI 的 `--screenshot`、`--diagnose` 等纯软件路径不创建 GL 上下文。
2. **重计算仍在 UI 线程**：内核为单线程、确定性实现；解析、成键、场景构建、拓扑/PXRD 等由资源预算约束但无进度条/取消按钮。100k 原子级结构可能需要数秒；正常晶体结构（数百至数千原子）为毫秒级。原版的线程池/SIMD/并行 XRD 未移植（以避免并发风险；确定性与串行等价性已由测试覆盖）。
3. **无 GUI 点击机器人**：`--smoke-test` 验证真实窗口启动与截图，交互逻辑（轨道相机、拾取、测量、编辑、库选择、确认框、关闭拦截）由单元/无头渲染测试与截图覆盖，未使用脚本化鼠标逐步点击（原版 `--script` 引擎未移植）。
4. **渲染栈差异**：视口是 CPU 投影 + 2D 分层绘制，不是原版 OpenGL 4.6 的 HDR/MSAA/SSAO/bloom/GPU 计时管线；视觉风格与科学读数保持一致，但**不是逐像素复刻**。原版的动态分辨率、GPU 计时等 GPU 专属特性不适用。
5. **未移植的可选能力**：手工键编辑 UI（内核 API 已移植并有测试）、多窗口、`.clnet` 导入/导出 UI 入口（内核读写与内置示例已具备）、`--bench`/`--capture-window`/`--script`。
6. **审计范围**：对 Rust 的复核为独立人工审计 + 确定性对抗样本/模糊测试 + 依赖图检查，非覆盖率引导的长期模糊测试；第三方 crate 源码未逐行审计。

更多安全建议与证据见 [docs/SECURITY_RUST_REVIEW.md](docs/SECURITY_RUST_REVIEW.md)。

---

## 六、验证与功能一致性

- **测试基线**：`cargo test --workspace` 在 debug 与 release 下全部通过——最终 **255 passed / 0 failed / 3 ignored**（3 项 ignored 为 1 项库诊断与 2 项内核基准诊断）：`crystal-core` 单元 95、核心 parity 75（+1 ignored）、`security_hardening` 20、`crystal-for-mini` 单元 79、CLI 集成 6、`bench_kernel` 2 ignored。`cargo fmt --all -- --check` 通过；`cargo clippy --workspace --all-targets` 0 deny errors（仅剩非阻塞风格提示）。分项见 [docs/VERIFICATION.md](docs/VERIFICATION.md)。
- **C++ 基线逐项复现**：`docs/baseline-cpp-tests.txt` 的全部 21 条 `ok:` 行都由 Rust 断言覆盖，并与 `target/.../--diagnose`、截图统计交叉核对。
- **库语料对拍**：`docs/baseline-library.tsv` 由原版 C++ 内核加载 263 个内置 CIF 生成（文件/原子/位点/键/空间群/化学式/晶胞参数/体积/周期/截断）；Rust 解析结果与 263 行逐列对比，**0 差异**；263/263 解析成功、无空结构。
- **CLI 合同**：`crates/crystal-mini/tests/cli.rs` 与 QA 矩阵覆盖 `--version`、`--help`、`--list-library`、`--diagnose`、`--screenshot`（含确定性哈希比对）、`--smoke-test`、非法参数退出码（1/2）与“不产生输出文件”。
- **真实窗口**：`--smoke-test` 打开真实窗口并打印 `SMOKE OK`；`--shot-ui` 生成完整界面截图；最终截图在 `screenshots/`。
- **与 C++ 的已知偏差**：单线程/无 SIMD（以确定性替代）、导出文件品牌字样 `crystal for mini`、`site_index` 用 `usize::MAX` 表示无位点、场景悬挂半键由渲染端裁剪、有意收紧的资源上限、POSCAR 无对称信息时沿用原版 Triclinic 分类。完整列表见验证报告第 8 节。

复现验证：

```powershell
cargo test --release --workspace --locked -j 2
cargo build --release --locked -j 2
.\target\release\crystal-for-mini.exe --smoke-test --scene .\crates\crystal-mini\assets\library\halite.cif --screenshot .\artifacts\smoke.png
```

---

## 七、三轮优化

优化在首轮验证通过（219 项测试 + 263/263 库 + 21 项基线）之后进行，全部保留回归测试与安全约束；详细数据、前后对比与决策见 [docs/OPTIMIZATION_ROUNDS.md](docs/OPTIMIZATION_ROUNDS.md)。

| 轮次 | 主题 | 主要改动 | 结果 |
| --- | --- | --- | --- |
| **R1** | 数据安全与界面打磨 | 未保存修改拦截（关闭/打开/库/拖放/拓扑示例）+ 保存/放弃/取消确认框；拖放打开本地结构；结构面板晶胞参数 a/b/c + α/β/γ 完整显示；9 项新状态机测试 | 数据丢失路径均有防护；真实窗口关闭拦截 E2E 验证；交互测试 56 项 |
| **R2** | 渲染与内核性能 | 渲染：色调映射/伽马 LUT、扫描跨度光栅化、预投影+深度排序、粗网格背景/暗角、快速无损 PNG 编码、交互网格预分配/LOD；内核：PXRD 每切片预算前置检查（100k 原子慢例 5.3 s → 4 ms）、相位递推/解析 Ewald 球范围、RDF 无分配 shift 枚举；XRD CSV 原子写入 | 软件渲染进程内耗时约 **−58~62%**、PNG 保存约 **−72~78%**；含耐久写入的最终 CLI 端到端约 **−32~36%**；PXRD 6 结构总耗时约 **3.9×**；RDF 约 **1.8×**；大结构 PXRD 不再超时 |
| **R3** | 安全加固 | 两个 crate 根 `#![forbid(unsafe_code)]`；设置 256 KiB 上限 + 有限值钳制 + 原子写入；panic hook + 帧级 `catch_unwind`；PNG/UI 截图/CSV 原子写入；`--smoke-test` 默认输出改到临时目录 | 低风险项 R-1/R-2/R-4/R-5/R-8/R-9 全部处理；安全复核再次 PASS |

---

## 八、架构

```text
crystal-for-mini/
├─ Cargo.toml / Cargo.lock           workspace，版本统一 1.0.0
├─ crates/
│  ├─ crystal-core/                 纯安全 Rust 科学内核（零依赖）
│  │  ├─ src/math.rs, cell.rs       向量/矩阵、任意三斜晶胞与精确周期镜像
│  │  ├─ src/elements*.rs           118 元素数据（Cordero/Bondi/CPK/光学）
│  │  ├─ src/spacegroup_data.rs     530 设置 / 7388 操作（spglib 数据）
│  │  ├─ src/symmetry.rs            对称操作解析、H-M/Hall/IT 解析、群生成
│  │  ├─ src/parsers.rs             CIF/XYZ/VESTA/POSCAR/PDB 读写、上限与校验
│  │  ├─ src/structure.rs           对称展开、去重、化学式、摘要
│  │  ├─ src/bonding.rs             周期成键、价态/离子/无序/氢键、手动键
│  │  ├─ src/topology.rs            周期网/HNF/环/`.clnet`
│  │  ├─ src/analysis.rs            PXRD/RDF/SAED/晶面/多面体指标/变换
│  │  └─ src/scene.rs               超胞/边界/多面体/AO 场景构建
│  └─ crystal-mini/                 GUI + CLI（crystal-for-mini.exe）
│     ├─ src/main.rs                 CLI、截图、smoke、诊断、panic hook
│     ├─ src/app.rs                  状态、文档生命周期、撤销/重做、确认框
│     ├─ src/panels.rs / widgets.rs  9 个模块、分析面板、控件
│     ├─ src/camera.rs              轨道相机、投影、拾取
│     ├─ src/viewport.rs            交互视口（egui 绘制 + 拾取）
│     ├─ src/software_render.rs     确定性 CPU 光栅化（PNG/截图）
│     ├─ src/export.rs              尺寸解析、PNG 写盘
│     ├─ src/theme.rs / i18n.rs     设计令牌、中英双语
│     ├─ src/settings.rs            设置持久化（%APPDATA%）
│     ├─ src/library_ui.rs          内嵌晶体库
│     └─ assets/                    263 CIF + index.tsv + examples + .clnet
├─ docs/                            审计、复核、验证、优化报告、基线
├─ screenshots/                     最终截图
├─ samples/                         CLI 试用示例（4 个结构 + 拓扑示例）
├─ tools/                           数据转换、验证、打包、基准脚本、C++ oracle
└─ source/crystalpp-1.7.0/          可选的外部 C++ 参考源码，仓库未附带
```

**设计取舍**：

- 使用 CPU 投影与 egui 绘图，减少应用层对 WGL、GL 函数表和字形缓存的手动管理。性能与结构复杂度、分辨率和硬件有关。
- 科学内核采用单线程实现，不依赖第三方 crate，以**显式工作量预算**换取可预测的最坏耗时，不把不可信输入交给并发/取消逻辑。
- 所有数据文件编译期内嵌，既保证“单文件便携”，又彻底移除运行期库目录路径拼接（审计 FS-01）。
- 每个子系统都有独立的上限、错误类型和测试；QA 的测试代码不修改生产代码，实现者与复核者分离。

---

## 九、已知限制

- 视口为 CPU 2D 分层渲染，不是原版 OpenGL 4.6 的真实 3D PBR 管线；不支持原版的动态分辨率、MSAA、SSAO、bloom、GPU 计时等 GPU 专属特性。PNG 导出的抗锯齿采用超采样实现。
- 未移植：`--script` 自动化引擎、`--bench`、`--capture-window`、多窗口、`.clnet` 导入/导出 UI（内核 API 与内置示例已具备）、手工键编辑 UI。
- 内核单线程；没有原版 TaskPool/SIMD/并行 XRD。100k 原子级结构仍可能在解析/场景构建上花费数秒（但受 64 MiB / 100k 位点等上限约束）。
- 文件大小/位点数/对称操作数等上限比原版更严格（64 MiB vs 512 MB，100k 位点等）；正常晶体学文件不受影响。
- 界面自动化测试以真实窗口 smoke + 截图 + 逻辑单元测试为主，未做逐像素的 GUI 点击机器人回归。
- 开发期单元测试数、性能数字与原始构建哈希以 [docs/VERIFICATION.md](docs/VERIFICATION.md) 和 [docs/OPTIMIZATION_ROUNDS.md](docs/OPTIMIZATION_ROUNDS.md) 为准；以上为开发期记录。公开版二进制摘要以 Release 的校验清单为准。

---

## 十、许可与致谢

- 本项目代码：**MIT License**，见 [LICENSE](LICENSE)。
- 原版 crystal++ 作者的 MIT 版权声明保留于 [LICENSE](LICENSE)。
- 空间群数据：spglib（BSD-3-Clause）；晶体结构库：Crystallography Open Database（CC0）；Cromer-Mann 散射因子：International Tables for Crystallography Vol. C。详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 与 `crates/crystal-mini/assets/library/SOURCES.md`。
- Rust 依赖：`eframe`/`egui`、`image`、`rfd`、`serde`/`serde_json`、`include_dir`（许可证与版本见 `Cargo.lock` 与 THIRD_PARTY_NOTICES）。

---

## 参与项目

欢迎在 [Issues](https://github.com/gagesulfonium-ui/crystal-for-mini/issues) 反馈问题。请附上软件版本、系统版本、操作步骤、预期结果与实际结果。涉及计算时，请注明晶胞参数、波长、超胞尺寸或成键设置。可以先用 [samples](samples/halite.cif) 中的公开示例复现，再提交最小测试用例。请删去截图、日志或结构文件中的个人信息与未公开研究数据。

修改解析或计算逻辑时，请在 `crates/crystal-core/tests` 补上回归用例。涉及显示时，请标明是交互窗口、`--shot-ui` 还是软件 PNG 导出，并附上相同视角的对照图。

## English summary

**Development platform: dsh · Rewrite in Rust**  
crystal for mini is a Windows x64 desktop viewer for crystal structures. It ports the scientific core of crystal++ 1.7.0 to Rust and ships with 263 structures. Explore periodic bonding, coordination polyhedra and diffraction patterns offline.

1. Download the [portable ZIP](https://github.com/gagesulfonium-ui/crystal-for-mini/releases/download/v1.0.0/crystal-for-mini-v1.0.0-win64.zip) and verify it against the SHA-256 list on the [release page](https://github.com/gagesulfonium-ui/crystal-for-mini/releases/tag/v1.0.0).
2. Extract the archive, start `crystal-for-mini.exe`, and press `L` to switch languages. A console window is expected in this version.
3. Press `Ctrl+L` and search for **Halite**. Drag to rotate, use the wheel to zoom, and press `M` to measure adjacent Na and Cl sites. Expect about 2.820 Å.

To build on Windows with the MSVC toolchain and Windows SDK, run `cargo build --release --locked -j 2` at the repository root. Run `cargo test --release --workspace --locked -j 2` for the test suite. The original C++ source tree is optional and is not distributed here.

Code is distributed under the [MIT license](LICENSE). See [third-party notices](THIRD_PARTY_NOTICES.md) and [structure data sources](https://github.com/gagesulfonium-ui/crystal-for-mini/blob/v1.0.0/crates/crystal-mini/assets/library/SOURCES.md).
