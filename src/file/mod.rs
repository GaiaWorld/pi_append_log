//! 文件后端的默认资源布局接口和实现占位。

use std::path::{Path, PathBuf};

use crate::storage::Layout;

/// 固定八位十进制文件名的默认布局。
pub struct DefaultFileLayout {
    root: PathBuf,
}

impl DefaultFileLayout {
    /// 创建指定目录下的默认布局。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Layout for DefaultFileLayout {
    type StructureId = u64;
    type Name = PathBuf;

    fn active_name(&self, structure_id: &Self::StructureId) -> Self::Name {
        self.root.join(format!("{structure_id:08}.active"))
    }

    fn closed_name(&self, structure_id: &Self::StructureId) -> Self::Name {
        self.root.join(format!("{structure_id:08}.closed"))
    }

    fn archive_name(&self, structure_id: &Self::StructureId) -> Self::Name {
        self.root.join(format!("{structure_id:08}.archive"))
    }

    fn parse_active_name(&self, name: &Self::Name) -> Option<Self::StructureId> {
        parse_name(name, &self.root, "active")
    }

    fn parse_closed_name(&self, name: &Self::Name) -> Option<Self::StructureId> {
        parse_name(name, &self.root, "closed")
    }

    fn parse_archive_name(&self, name: &Self::Name) -> Option<Self::StructureId> {
        parse_name(name, &self.root, "archive")
    }
}

fn parse_name(path: &Path, root: &Path, state: &str) -> Option<u64> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.parent()?.as_os_str() != "" {
        return None;
    }
    let stem = relative.file_stem()?.to_str()?;
    if stem.len() != 8 || !stem.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if relative.extension()?.to_str()? != state {
        return None;
    }
    let id = stem.parse::<u64>().ok()?;
    (id > 0).then_some(id)
}
