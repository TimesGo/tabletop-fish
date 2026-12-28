# 素材来源与授权 · Asset provenance

[MIT 许可](LICENSE)覆盖本项目中由作者及贡献者有权授权的代码、文档、演示媒体、贴图和生成数据。允许单独使用、修改、商用和再分发，分发副本或实质部分时须保留版权和许可声明。第三方依赖保留各自的许可。

| 文件 | 来源与用途 |
| --- | --- |
| [22 张鱼类贴图](src/render/fish) | 使用 OpenAI ImageGen 生成侧面、正面、俯视及锦鲤另一侧的参考图，校准轮廓、鳍缘和眼位后烘焙成图集。 |
| [中国斗鱼](src/render/paradise.png) | 沿用早期以 ImageGen 参考图制作的透明贴图。 |
| [鱼体数据](src/fish/plates.rs) | 由标定结果生成，记录截面、鳍轮廓和贴图坐标。数据用于视觉表现，不是生物测量数据。 |
| [程序图标](src/icon.rs) | Rust 代码绘制，供托盘与 Windows 可执行文件使用。 |
| [图鉴与演示](docs/media) | 项目渲染的 23 种鱼和鼠标互动示例。 |

编译直接使用已提交的贴图和数据，不需要图像生成服务。原始参考图和离线标定脚本未随仓库提供。界面使用 Windows 系统字体，仓库和程序包均不附带字体文件。

The project uses OpenAI ImageGen reference images, followed by landmark calibration and texture baking. The checked-in atlases and geometry are sufficient to build offline once dependencies are available. Raw references and baking tools are not included. The MIT license applies to the extent of the contributors’ rights, including standalone commercial reuse of these assets. Third-party dependencies retain their own licenses.
