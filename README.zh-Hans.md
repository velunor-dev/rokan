# Rokan

[![English](https://img.shields.io/badge/English-6E7781?style=flat-square)](README.md)
[![简体中文](https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-0969DA?style=flat-square)](README.zh-Hans.md)
[![日本語](https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-6E7781?style=flat-square)](README.ja.md)
[![한국어](https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-6E7781?style=flat-square)](README.ko.md)
[![Русский](https://img.shields.io/badge/%D0%A0%D1%83%D1%81%D1%81%D0%BA%D0%B8%D0%B9-6E7781?style=flat-square)](README.ru.md)

Rokan 是一个 SSH 客户端，把终端、文件传输和服务器管理放在一个窗口里。

Mac 版是用 SwiftUI 和 AppKit 编写的原生应用，Windows 和 Linux 版用 [GPUI](https://www.gpui.rs) 绘制界面，各端共用同一套 Rust 核心。

官网：[rokan.dev](https://rokan.dev)

<table>
  <tr>
    <td width="33%" align="center"><img src="docs/images/overview.zh-Hans.webp" alt="总览"><br>总览</td>
    <td width="33%" align="center"><img src="docs/images/terminal.zh-Hans.webp" alt="终端和文件"><br>终端和文件</td>
    <td width="33%" align="center"><img src="docs/images/topology.zh-Hans.webp" alt="隧道拓扑"><br>隧道拓扑</td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/images/containers.zh-Hans.webp" alt="容器"><br>容器</td>
    <td width="33%" align="center"><img src="docs/images/sites.zh-Hans.webp" alt="站点和证书"><br>站点和证书</td>
    <td width="33%" align="center"><img src="docs/images/ai.zh-Hans.webp" alt="AI 访问密钥"><br>AI 访问密钥</td>
  </tr>
</table>

## 由来

管理几台服务器，往往要同时开着终端、文件传输工具和服务器面板。Rokan 的初衷，是用一个工具把这些都做好，并且做到：

- **占用低**：核心用 Rust 编写，各端都不内嵌浏览器。
- **安全**：密码和私钥在本机加密保存，云端备份加密后才上传，客户端代码全部公开。
- **大而全**：终端、文件、监控、站点、防火墙和容器，都在一个窗口里。

## 功能

- 整理主机，分屏使用终端，断线后恢复 SSH 会话。
- 通过 SFTP 传输文件，用内置或外部编辑器编辑远程文件，转发端口。
- 在多台主机上运行保存的命令。
- 监控资源和服务器之间的延迟，测试路由，对比基准测试结果，管理 Docker 容器。
- 管理 Linux 服务、防火墙、nginx 站点和证书，从在线目录安装 Redis、PostgreSQL 等插件。
- 通过 TLS 或 WireGuard 把端口从一台服务器转发到另一台。
- 用一条命令添加 Windows 主机，在总览查看桌面预览，查看资源、进程和服务。
- 记录服务器和域名的费用与到期时间，到期前提醒。
- 把主机和设置加密备份到文件或 Rokan 账户。
- 通过 MCP 或 `rokan` 命令行工具，让本机的 AI 工具在限定范围内访问，允许后还能操作 Windows 主机的桌面。

## 系统要求

- macOS 14 或更高版本，Apple 芯片或 Intel。
- Windows 10 1809 或更高版本，x64。
- Linux，x86-64 或 ARM64，GNOME 或 KDE 桌面：Ubuntu 22.04、Debian 12、Fedora 40 或更高版本。

可选安装的 agent 支持以下服务器：

- 使用 systemd 的 Linux，x86-64 和 ARM64。
- macOS，Apple 芯片和 Intel。
- Windows 10 1809、Windows Server 2019 或更高版本，x86-64。

**agent 以 root 身份运行**，在 Windows 上以系统账户运行，请只授权给可信的管理员。

不登录账户也能使用 Rokan。登录和云端备份使用 rokan.dev 的服务，服务端代码不在本仓库中。

## 安装

[![下载 macOS 版](https://img.shields.io/badge/macOS-%E4%B8%8B%E8%BD%BD-0969DA?style=for-the-badge&logo=apple&logoColor=white)](https://rokan.dev/releases/macos/latest) [![下载 Windows 版](https://img.shields.io/badge/Windows-%E4%B8%8B%E8%BD%BD-0969DA?style=for-the-badge)](https://rokan.dev/releases/windows/latest) [![下载 Linux 版](https://img.shields.io/badge/Linux-%E4%B8%8B%E8%BD%BD-0969DA?style=for-the-badge&logo=linux&logoColor=white)](https://rokan.dev/releases/linux/latest)

所有版本见 [GitHub 发布页](https://github.com/velunor-dev/rokan/releases)。在 Mac 和 Linux 上也可以用终端安装：

```sh
# macOS
curl -fsSL https://rokan.dev/install.sh | sh
# Linux
curl -fsSL https://rokan.dev/releases/linux/install.sh | sh
```

在 Linux 上，这条命令把 Rokan 装在你的用户目录里，以后在应用内更新。deb 和 rpm 安装包给所有用户安装，并添加软件源，以后随系统一起更新。

macOS 应用是自签名的，没有经过 Apple 公证，macOS 和 Windows 的安装程序也都没有签名，因此打开下载的安装程序时，macOS 和 Windows 会弹出警告。继续安装的方法：

- macOS：打开「系统设置」→「隐私与安全性」，点按「仍要打开」。
- Windows：点击「更多信息」→「仍要运行」。

## 路线图

下一个版本：

- 性能优化：启动和响应更快，占用内存更少。

以后：

- 更多服务器管理工具，包括 Apache 的可视化配置。
- 云端监控和告警通知。
- 手机应用和多设备同步。

## 参与贡献

构建方法和检查步骤见[贡献指南](CONTRIBUTING.md)（英文）。首次贡献需要签署[贡献者许可协议](CLA.md)（英文）。

## 安全

请按 [SECURITY.md](SECURITY.md)（英文）的说明私下报告漏洞，不要发到公开的 issue 里。

## 许可证

Rokan 使用 [GPL-3.0-only](LICENSE) 许可证。

## 商标

各发行版的名称和标志归其所有者所有，见[发行版图标来源](apple/RokanKit/Sources/RokanViews/Resources/Distributions/README.md)（英文）。

## 联系方式

hello@rokan.dev
