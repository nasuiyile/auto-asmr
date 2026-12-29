# auto-asmr-chromium（浏览器插件，开发中）

Chrome / Edge 版处理整个标签页的声音，Firefox 版处理网页中可访问的音视频。引擎是桌面 Rust 版的同一份代码（编译成 WebAssembly），配置文件与桌面版、安卓版通用。

## 构建

需要 Rust 和它的 wasm 目标（`rustup target add wasm32-unknown-unknown`）：

```bash
./build.sh
```

然后在 `chrome://extensions` 打开「开发者模式」，「加载已解压的扩展程序」选 `extension/` 目录。

Firefox 版用 `./build.sh --zip` 构建，需要 Python 3 和 zip。在 `about:debugging#/runtime/this-firefox` 点「临时载入附加组件」，选择 `dist/auto-asmr-firefox.zip`。

## 文档

- [浏览器插件](../doc/chromium.md)：安装、使用、做法、延时、性能、测试、代码结构
