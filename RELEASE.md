# crystal for mini v1.0.0

**开发平台：dsh · Rewrite in Rust · Windows x64 · MIT**

从晶体库选中岩盐，旋转晶胞，测量 Na–Cl 距离，再查看对应的粉末衍射峰。这是 crystal++ 1.7.0 科学内核的 Rust 重写版，支持中英文界面和离线使用。

## 下载

| 文件 | 用途 |
| --- | --- |
| `crystal-for-mini-v1.0.0-win64.zip` | 推荐。含程序、示例、截图、许可证和文档，解压后启动 |
| `crystal-for-mini.exe` | 仅程序，内嵌 263 份晶体结构。再分发时请保留许可与第三方声明 |
| `crystal-for-mini-v1.0.0-source.zip` | 源码、锁文件、单元测试和参考数据 |
| `SHA256SUMS.txt` | 上述三个文件的 SHA-256，GitHub 自动生成的源码压缩包不在清单中 |

在 PowerShell 中执行 `Get-FileHash .\crystal-for-mini.exe -Algorithm SHA256` 核对独立程序。EXE 未做代码签名。双击时系统会同时打开控制台，图形窗口与 CLI 共用同一个程序。

## 本版功能

- 支持 CIF、XYZ、VESTA、POSCAR 和 PDB。覆盖 230 个空间群、530 个 Hall 设置。
- 可查看配位多面体和周期网络，测量距离与角度，分析 PXRD、RDF、SAED 和晶面。
- 可导出 PNG、结构文件和粉末衍射 CSV。窗口使用 CPU 投影和 egui 绘制，软件 PNG 导出支持超采样。
- 计算密集的任务仍会占用 UI 线程。大结构请从较小超胞开始。交互画质与原版 OpenGL 管线存在差异。

## 公开构建记录

本版在隔离目录中按 Cargo.lock 离线构建，映射了编译路径。清理了开发路径及三份 CIF 中的转换路径或通讯字段，更新了数据校验表。开发期报告里的旧 EXE 哈希仅用于追溯历史测试。

- Windows x64 Release 测试通过 255 项，失败 0 项，跳过 3 项。另行验证了版本号和岩盐的 8 个原子、24 条键及空间群 225。
- 可执行文件 SHA-256 为 `e2570ab5ca1d17f870f5f71e6a213a9490cb971cd134669b21e7370322a10494`。
- 两个间接依赖有停止维护公告，分别为 [paste](https://rustsec.org/advisories/RUSTSEC-2024-0436.html) 和 [ttf-parser](https://rustsec.org/advisories/RUSTSEC-2026-0192.html)。保持原锁定版本，后续升级 GUI 栈时需复核。

[使用与构建说明](https://github.com/gagesulfonium-ui/crystal-for-mini/blob/v1.0.0/README.md) · [许可](https://github.com/gagesulfonium-ui/crystal-for-mini/blob/v1.0.0/LICENSE) · [第三方声明](https://github.com/gagesulfonium-ui/crystal-for-mini/blob/v1.0.0/THIRD_PARTY_NOTICES.md)

**English** · Developed on dsh. This Rust rewrite bundles 263 structures and supports offline viewing, measurements and diffraction analysis. Choose the win64 ZIP for examples and documentation. The unsigned Windows executable also opens a console for CLI output.
