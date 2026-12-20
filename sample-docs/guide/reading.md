# 阅读功能说明

MyViewer 使用 `pulldown-cmark` 解析 Markdown，并用内置的轻量高亮器做代码高亮。

## 行内样式

支持 **加粗**、*斜体*、~~删除线~~、`行内代码`，以及 [外部链接](https://example.com) 和[站内链接](./notes.md)。

自动链接：https://example.com

## 代码块

```rust
use std::fs;
use std::path::Path;

/// 递归扫描 Markdown 文件
fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown"))
        .unwrap_or(false)
}
```

```javascript
const SAVE_DELAY = 600;

function debounceSave(textarea, save) {
  let timer = null;
  textarea.addEventListener('input', () => {
    clearTimeout(timer);
    timer = setTimeout(save, SAVE_DELAY);
  });
}
```

```bash
# 开发模式
cargo run --release --manifest-path native/Cargo.toml

# 打包发布
cd native && cargo build --release
```

```json
{
  "productName": "MyViewer",
  "version": "0.1.0"
}
```

## 引用与列表

> 阅读是最低成本的输入方式。
> 而随手记下的东西，才真正属于你。

1. 打开本地文件夹
2. 在左侧选择文档
3. 在右侧随手记笔记

- 支持无序列表
  - 支持嵌套
- 支持 [相对路径图片](../images/demo.png)

![相对路径图片](../images/demo.png)

## 表格

| 字体 | 用途 | 示例 |
| --- | --- | --- |
| 无衬线 | 正文阅读 | 本地 Markdown 阅读器 |
| 等宽字体 | 代码与笔记 | `fn main() {}` |

阅读下一篇：[笔记功能说明](./notes.md)
