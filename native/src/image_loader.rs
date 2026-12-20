//! 受限的 `file://` 图片字节加载器：只读取允许根目录（当前文档文件夹、笔记目录）内的本地文件。
//! 注册在 egui_extras 的 FileLoader 之后，利用 egui“后注册者优先”的规则先于 FileLoader 生效，
//! 避免 `../` 越界或 `file:///` 指向任意本地文件的图片绕过校验。

use crate::core;
use egui::load::{Bytes, BytesLoadResult, BytesLoader, BytesPoll, LoadError};
use egui::mutex::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

type Entry = Result<Arc<[u8]>, String>;

#[derive(Default)]
pub struct ImageLoader {
    roots: RwLock<Vec<PathBuf>>,
    cache: Mutex<HashMap<String, Entry>>,
}

impl ImageLoader {
    /// 更新允许读取图片的根目录，并清空旧文件夹的缓存。
    pub fn set_roots(&self, roots: Vec<PathBuf>) {
        *self.roots.write().unwrap() = roots;
        self.cache.lock().clear();
    }
}

impl BytesLoader for ImageLoader {
    fn id(&self) -> &str {
        egui::generate_loader_id!(ImageLoader)
    }

    fn load(&self, _ctx: &egui::Context, uri: &str) -> BytesLoadResult {
        if !uri.starts_with("file://") {
            return Err(LoadError::NotSupported);
        }
        let cached = self.cache.lock().get(uri).cloned();
        let entry = match cached {
            Some(entry) => entry,
            None => {
                let resolved = {
                    let roots = self.roots.read().unwrap();
                    core::resolve_local_image(uri, &roots)
                };
                let entry = match resolved {
                    Ok(path) => std::fs::read(&path)
                        .map(|bytes| Arc::from(bytes.into_boxed_slice()))
                        .map_err(|e| format!("读取图片失败：{e}")),
                    Err(e) => Err(e),
                };
                self.cache.lock().insert(uri.to_owned(), entry.clone());
                entry
            }
        };
        match entry {
            Ok(bytes) => Ok(BytesPoll::Ready {
                size: None,
                bytes: Bytes::Shared(bytes),
                mime: None,
            }),
            Err(err) => Err(LoadError::Loading(err)),
        }
    }

    fn forget(&self, uri: &str) {
        self.cache.lock().remove(uri);
    }

    fn forget_all(&self) {
        self.cache.lock().clear();
    }

    fn byte_size(&self) -> usize {
        self.cache
            .lock()
            .values()
            .map(|entry| entry.as_ref().map_or(0, |bytes| bytes.len()))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loader_serves_only_allowed_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("a b.png"), b"png-bytes").unwrap();
        std::fs::write(tmp.path().join("secret.png"), b"secret").unwrap();

        let loader = ImageLoader::default();
        loader.set_roots(vec![docs.clone()]);
        let ctx = egui::Context::default();

        let inside_uri = format!("{}a%20b.png", core::path_to_file_uri(&docs));
        match loader.load(&ctx, &inside_uri) {
            Ok(BytesPoll::Ready {
                bytes: Bytes::Shared(bytes),
                ..
            }) => assert_eq!(&*bytes, &b"png-bytes"[..]),
            _ => panic!("允许目录内的图片应加载成功"),
        }

        // 根外文件必须失败且返回 Loading，不能返回 NotSupported 回退给 egui_extras FileLoader
        let outside_uri = format!("{}secret.png", core::path_to_file_uri(tmp.path()));
        match loader.load(&ctx, &outside_uri) {
            Err(LoadError::Loading(_)) => {}
            _ => panic!("允许目录外的图片必须被拒绝"),
        }
        assert!(matches!(
            loader.load(&ctx, "https://example.com/a.png"),
            Err(LoadError::NotSupported)
        ));
    }
}
