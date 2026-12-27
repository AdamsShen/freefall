# Windows Tauri MSI 的 brain 运行时打包

`build-poc-msi.ps1` 现在构建一个自带 brain 运行时的 per-user MSI，而不是只装
`freefall-windows-app.exe`。

## 安装目录布局

MSI 安装到 `%LOCALAPPDATA%\Freefall`，包含：

```text
%LOCALAPPDATA%\Freefall\
  bin\freefall-windows-app.exe
  brain\python\python.exe
  brain\python\python313._pth
  brain\python\python313.zip
  brain\python\Lib\site-packages\...
```

`clients/windows-app/src/brain_service.rs` 的 `bundled_python` 用
`exe.parent()?.parent()` 作为安装根目录，再查找
`brain\python\python.exe`。因此客户端必须位于 `bin\`，brain 必须位于
`brain\python\`；这两者由 `test-stage-layout.ps1` 离线核对。

## 实现取舍

- 未使用 PyInstaller：当前仓库和构建机都没有固定/锁定的 PyInstaller；它还会引入
  未签名的 bootloader，并改变 `brain_service` 已有的
  `python.exe -m freefall.cli serve` 启动契约。
- 复用已由 CLI MSI 验证过的 python.org Windows embeddable Python，版本与
  SHA-256 固定；每个 `.exe/.dll/.pyd` 都校验精确的 Authenticode 签名主体与
  证书指纹，避免 Smart App Control 拦截未签名 standalone Python。
- 依赖来自 `scripts/brain-lock-windows.txt`，只装 wheel，`--no-deps`、
  `--require-hashes`；brain 本身以 `--no-build-isolation --no-index` 从当前
  checkout 离线构建。`python313._pth` 把 `Lib\site-packages` 和 `import site`
  写入嵌入式 Python 的 `sys.path`。
- 不带任何仓库 `.venv`、PATH Python 或用户环境变量依赖。暂存后以
  `python.exe -I -B` 运行；`-I` 隔离 `PYTHONPATH`/`PYTHONHOME`/user site，`-B`
  禁止运行时写 bytecode。
- 没有修改 Cargo 配置。现有 release 客户端通过 `check_msi.py imports`，不依赖
  Visual C++ runtime DLL。

## 命令

构建机前提：Windows、Cargo、.NET 8（运行 WiX 5.0.2；本地没有缓存
`wix.exe` 时还需要 dotnet SDK 安装固定版本 WiX）以及与 embeddable Python
同为 3.13 的宿主 Python（只用于构建/安装依赖，不会进入运行路径；若传入
`-PythonArchive`，仍强制校验固定 SHA-256）。

完整构建（默认编译 release，随后 staging、离线布局检查、WiX 5 MSI）：

```powershell
pwsh clients/windows-app/packaging/build-poc-msi.ps1 -HostPython python
```

复用已下载的 python.org 归档做可重复 staging 与离线布局检查：

```powershell
pwsh clients/windows-app/packaging/stage-brain-runtime.ps1 `
  -StageDir clients/windows-app/target/poc-msi/stage `
  -WorkDir clients/windows-app/target/poc-msi/brain-work `
  -PythonArchive clients/windows/packaging/out/python-embed.zip `
  -HostPython python

pwsh clients/windows-app/packaging/test-stage-layout.ps1 `
  -Stage clients/windows-app/target/poc-msi/stage
```

离线静态/布局测试：

```powershell
python -m pytest -q tests/test_windows_app_msi_brain.py
```

`test-stage-layout.ps1` 会把暂存树复制到带空格的临时路径，移除仓库 PATH 并把
`PYTHONPATH`/`PYTHONHOME`/`PYTHONUSERBASE` 指向诱饵目录，然后以 `-I -B` 导入
`freefall.cli`、`pywintypes`、`win32api`、`win32con`、`win32job`、
`mcp.os.win32.utilities`，并执行 `python -m freefall.cli serve --help`。

## 验收清单

- [x] 暂存脚本固定 python.org embeddable 版本、SHA-256 与精确 Authenticode 签名。
- [x] 依赖仅来自 Windows hash lock 的 wheel，brain 离线构建，无机器 pip 配置。
- [x] 剔除 setuptools/pythonwin 等未使用内容，按可重定位方式预编译并验证导入。
- [x] 离线目录布局与隔离导入检查（复制到含空格临时目录、清空 PATH/注入诱饵变量）。
- [x] 本机用 WiX 5.0.2 编出 `target\poc-msi\Freefall.msi`，并读取 MSI File 表确认
      包含 `bin\freefall-windows-app.exe` 与 `brain\python\...` 的完整文件项。
- [ ] 在无仓库、无 `.venv`、无系统 Python 的全新 Windows 用户/虚拟机中实际安装
      MSI，启动应用并确认它发现并通过 `brain_service` 启动 bundled brain。
- [ ] 无 WebView2 的干净 Windows 虚拟机安装与首次启动（Evergreen bootstrapper）。
- [ ] 从旧版 POC MSI 升级（旧版与当前默认版本均为 0.1.0；真实发布需提升版本）。
- [ ] 运行中升级/卸载无孤儿 brain 进程、无残留文件。
- [ ] Antivirus / Smart App Control、真实代码签名与首次启动耗时记录。

以上未勾选项必须在真实 Windows 干净机/独立账户上执行后才能勾选；自动测试和本机
MSI 编译不能替代这些实机门禁。
