use super::{AppendOptions, Layout};

pub(super) async fn continue_empty_active() -> pi_result::Result<bool> {
    Ok(false)
}

impl AppendOptions {
    pub(super) fn default_inner() -> Self {
        Self { durable: true }
    }
}

pub(super) fn default_archive_name<L: Layout + ?Sized>(
    layout: &L,
    structure_id: &L::StructureId,
    prefix: Option<&str>,
    suffix: Option<&str>,
) -> pi_result::Result<L::Name> {
    if prefix.is_none() && suffix.is_none() {
        Ok(layout.archive_name(structure_id))
    } else {
        Err(pi_result::error_stack::Report::new(
            pi_result::ErrorKind::Unsupported,
        ))
    }
}
