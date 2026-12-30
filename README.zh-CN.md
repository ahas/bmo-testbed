[English](README.md) | [한국어](README.ko.md) | [日本語](README.ja.md) | **简体中文**

# bmo-testbed

一个通用测试台，服务于由多个调用方和多个仓库共享的一台机器：为所有重型测试和构建命令提供统一队列，提供带变更选择的
全量测试套件运行器、快速静态检查，以及将仓库按版本发布部署到其所在机器上的能力。

- **它只了解机制。** 它不按名称认识任何仓库。使用它的仓库在根目录下的一个文件 `testbed.toml`
  （`docs/declaration.md`）中声明如何测试、检查、构建和部署，各仓库之间的所有差异都写在那里。
- **它提供的是一个二进制文件** `bmo-testbed`、构成它的各个 crate，以及工具主机运行的一个工具 `testbed/deploy`，
  harness 的会话通过它把一次提交上线。它的命令、退出码、读取的环境变量、读取的声明、发送的事件、`serve` 启动的
  HTTP 服务、`mcp` 启动的 harness 插件、托管部署工具以及它们查询的放置端点，构成了它的全部边界
  （`docs/boundary.md`），路由和工具列于 `docs/openapi.json`。
- **它是上游：** harness 在不运行任何其他东西的情况下，通过它的 MCP 服务器和 `bmo-testbed` 技能把它作为第一个入口。
- **它不依赖任何其他仓库，** 只有基础库 `bmo-text`、`bmo-console-face`、`bmo-app-call`、`bmo-app-service`、`bmo-app-transport`、`bmo-secret-shapes`，以及仅供测试使用的 `bmo-app-testing`
  除外。

## 文档

| 文档 | 说明 |
|---|---|
| `docs/testbed.md` | 队列：通道、轮次、队首与下一个、等待、宽度、结果行、语言、放置 |
| `docs/suite.md` | 全量套件运行：扫描、通道、隔离栅、测试数据库、失败的运行再跑一次、每日全量运行、遍历本机仓库的夜间轮次 |
| `docs/checks.md` | 一次变更会运行哪些测试、静态检查、快速检查、变更检查、导入、测试数量 |
| `docs/deploy.md` | 发布版本、采用、单元标记、部署运行、进度、托管部署工具、回滚、拒绝、备份、Cargo 构建目录 |
| `docs/artifacts.md` | 单元制品：把一个仓库的发布版本连同清单和签名打包，以及从该文件进行部署 |
| `docs/install.md` | 安装：把索引的预设文件中的一个预设装到一台新机器上、每个仓库的 `install.toml`、按顺序执行并各以一行 JSON 输出的步骤 |
| `docs/supervise.md` | 监管器：在没有 systemd 用户管理器的机器上，用同样的单元文件运行整套服务，并提供 `systemctl`、`systemd-run` 和 `journalctl` 的替身 |
| `docs/backup.md` | 数据备份：备份什么、备份到哪里、多久一次、轮换、恢复演练、手动恢复、设置 |
| `docs/declaration.md` | `testbed.toml` 的 schema |
| `docs/boundary.md` | 所有命令、退出码、状态字段、环境变量、事件、记录、HTTP 服务、harness 插件、托管部署工具、放置端点以及版本规则 |
| `docs/openapi.json` | 由代码生成的 HTTP 服务路由与成员，以及 harness 插件的工具 |
| `docs/PERSONAL-DATA.md` | 本仓库中绝不能出现的内容（人名、地址、路径、设备或网络信息、智能体或产品名称），以及执行这一规则的检查 |

## 布局

| 目录 | 内容 |
|---|---|
| `core/` | 队列、通道、轮次、运行及其结果、语言、内存限制、声明读取器和策略加载器 |
| `suite/` | 全量套件运行器、变更选择、静态检查、快速检查、Cargo 命令以及构建目录清理 |
| `deploy/` | 发布版本、部署树链接、单元链接、部署运行、进度、回滚和备份，`guidance/` 中代理提示词里属于本服务的部分 |
| `install/` | 安装：预设文件、安装声明、模板标记，以及针对机器的各运行阶段 |
| `supervise/` | 监管器：读取单元文件，运行、重启和停止其进程，控制套接字和替身 |
| `backup/` | 数据备份：将机器上的数据库和数据目录导出、打包、发送到目的地、轮换，并通过演练进行恢复 |
| `packaging/` | `bmo` 软件包及其渠道：软件包构建、发布到软件包主机、`bmo` 命令和引导式安装 |
| `cli/` | `bmo-testbed` 二进制：读取每个命令的参数并交给各个 crate |
| `client/` | 对外发布的客户端：HTTP 服务的成员、查询和错误码，以及调用每个路由的客户端 |
| `record/` | 每个命令写入、服务读取的记录：测试运行、部署、日志行、重启和事件 |
| `service/` | 建立在记录和通道之上的 HTTP 服务及其事件流 |
| `plugin/` | harness 插件：MCP 服务器的工具、OpenAPI 文档和 `bmo-testbed` 技能 |
| `tools/` | 工具主机运行的工具，每个都是附带清单和输入 schema 的 crate：`deploy` 为 harness 的会话把一次提交上线 |
| `units/` | 本仓库的部署所维护的用户单元：Cargo 构建目录清理，数据备份的快照、介质和演练，它们的定时器，以及测试台启动或分发的每个单元所运行的 slice |
| `policy/` | 测试台自身的固定数值和文字，由 `core` 的策略加载器读取 |
| `docs/` | 上述文档 |

根目录下有保存版本号的 Cargo 工作区清单及其锁文件、格式化工具的设置、本仓库自己的 `testbed.toml`，以及
`CLAUDE.md`。

## 版本

- **整个仓库只有一个版本，** 即工作区的版本，也就是 BMO 套件的版本：只在所有者宣布整个套件发布时按语义化版本
  变动，两次发布之间的部署以当天的 nightly 命名（`docs/boundary.md`，「Versions」；`docs/deploy.md`，
  「The deployed version」）。
- **声明会写明其模式（schema）的主版本，** 读取其他主版本的测试台会拒绝它，因此使用方只会有意识地迁移到新的模式；
  套件的版本不会改变这个主版本。
