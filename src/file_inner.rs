//! 文件后端的配对实现。

use super::*;

impl FileClosed {
    pub(super) fn clone_inner(&self) -> Self {
        Self {
            owner: Arc::clone(&self.owner),
            structure_id: self.structure_id,
            structure_key: self.structure_key.clone(),
        }
    }

    pub(super) fn eq_inner(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner) && self.structure_id == other.structure_id
    }
}

impl DefaultFileLayout {
    pub(super) fn new_inner(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub(super) fn validate_default_structure_id_inner(structure_id: &u64) -> pi_result::Result<()> {
        if !(1..=99_999_999).contains(structure_id) {
            return Err(kind_error(pi_result::ErrorKind::ResourceExhausted));
        }
        Ok(())
    }

    pub(super) fn segment_name_inner(layout: &DefaultFileLayout, structure_id: &u64) -> PathBuf {
        layout.root.join(structure_key(*structure_id))
    }

    pub(super) fn archive_name_inner(layout: &DefaultFileLayout, structure_id: &u64) -> PathBuf {
        layout
            .root
            .join(format!("{}.archive", structure_key(*structure_id)))
    }

    pub(super) fn archive_name_with_affixes_inner(
        layout: &DefaultFileLayout,
        structure_id: &u64,
        prefix: Option<&str>,
        suffix: Option<&str>,
    ) -> pi_result::Result<PathBuf> {
        let prefix = prefix.unwrap_or("");
        let suffix = suffix.unwrap_or(".archive");
        // 修饰是字面名称片段，不是路径；两种分隔符在所有平台上均拒绝。
        for affix in [prefix, suffix] {
            let bytes = affix.as_bytes();
            if affix.contains(['/', '\\'])
                || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
            {
                return Err(kind_error(pi_result::ErrorKind::InvalidInput));
            }
        }
        let name = format!("{prefix}{}{suffix}", structure_key(*structure_id));
        validate_file_name(std::ffi::OsStr::new(&name))?;
        let path = layout.root.join(name);
        validate_direct_path(&layout.root, &path)?;
        Ok(path)
    }

    pub(super) fn parse_segment_name_inner(layout: &DefaultFileLayout, name: &Path) -> Option<u64> {
        parse_name(name, &layout.root, "segment")
    }

    pub(super) fn parse_archive_name_inner(layout: &DefaultFileLayout, name: &Path) -> Option<u64> {
        parse_name(name, &layout.root, "archive")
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
    if state == "segment" {
        if relative.extension().is_some() {
            return None;
        }
    } else if relative.extension()?.to_str()? != state {
        return None;
    }
    let id = stem.parse::<u64>().ok()?;
    (id > 0).then_some(id)
}

pub(super) fn validate_layout_paths_for_id_impl<L>(
    root: &Path,
    layout: &L,
    id: u64,
) -> pi_result::Result<()>
where
    L: Layout<StructureId = u64, Name = PathBuf>,
{
    // 后端先拒绝不可表示的身份，不能把超界 ID 交给布局校验或无 Result 命名。
    if id == 0 || id > i64::MAX as u64 {
        return Err(kind_error(pi_result::ErrorKind::ResourceExhausted));
    }
    layout.validate_structure_id(&id)?;
    validate_direct_path(root, &layout.segment_name(&id))?;
    validate_direct_path(root, &layout.archive_name(&id))
}

fn validate_direct_path(root: &Path, path: &Path) -> pi_result::Result<()> {
    let invalid = || kind_error(pi_result::ErrorKind::InvalidInput);
    if !root.is_absolute() || !path.is_absolute() || path.parent() != Some(root) {
        return Err(invalid());
    }
    let name = path.file_name().ok_or_else(invalid)?;
    // 比较原始相对名称，拒绝被 Path 组件归一化隐藏的 ./、尾随分隔符等。
    if path.strip_prefix(root).map(Path::as_os_str).ok() != Some(name) {
        return Err(invalid());
    }
    validate_file_name(name)
}

fn validate_file_name(name: &std::ffi::OsStr) -> pi_result::Result<()> {
    let invalid = || kind_error(pi_result::ErrorKind::InvalidInput);
    if name.is_empty() || name.as_encoded_bytes().contains(&0) {
        return Err(invalid());
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        // 使用 UTF-16 检查，不要求合法 Windows 文件名必须可转换成 UTF-8。
        if name
            .encode_wide()
            .any(|c| c < 32 || matches!(c, 34 | 42 | 47 | 58 | 60 | 62 | 63 | 92 | 124))
        {
            return Err(invalid());
        }
        let text = name.to_string_lossy();
        if text.ends_with(['.', ' ']) {
            return Err(invalid());
        }
        // DOS 设备名即使附带扩展名仍保留，设备名前的尾随空格也不能绕过检查。
        let stem = text
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|number| {
                matches!(
                    number,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(super) fn structure_key_impl(structure_id: u64) -> String {
    format!("{structure_id:08}")
}

struct OperationLease {
    // 持有操作锁直到前台和后台持有者全部释放。
    _guard: async_lock::MutexGuardArc<()>,
}

struct GuardedWriteBuffer<B> {
    // 本阶段拥有或借用的写入缓冲，保留原恢复协议。
    buffer: B,
    // 共享操作锁租约，保证取消后的后台写入仍互斥。
    lease: Arc<OperationLease>,
}

struct GuardedDetached<B> {
    // 本阶段拥有或借用的写入缓冲，保留原恢复协议。
    buffer: B,
    // 脱离后的锁租约，直到后台写入结束才释放。
    _lease: Arc<OperationLease>,
}

struct GuardedRecovery<R> {
    // 从脱离缓冲恢复原缓冲所需的恢复信息。
    recovery: R,
    // 共享操作锁租约，保证取消后的后台写入仍互斥。
    lease: Arc<OperationLease>,
}

impl<B: AsRef<[u8]>> AsRef<[u8]> for GuardedWriteBuffer<B> {
    fn as_ref(&self) -> &[u8] {
        self.buffer.as_ref()
    }
}

impl<B: AsRef<[u8]>> AsRef<[u8]> for GuardedDetached<B> {
    fn as_ref(&self) -> &[u8] {
        self.buffer.as_ref()
    }
}

impl<B: pi_async_fs::DetachableWriteBuffer> pi_async_fs::DetachableWriteBuffer
    for GuardedWriteBuffer<B>
{
    type Detached = GuardedDetached<B::Detached>;
    type Recovery = GuardedRecovery<B::Recovery>;

    fn try_detach(
        self,
    ) -> pi_result::RawResult<(Self::Detached, Self::Recovery), pi_async_fs::BufferFailure<Self>>
    {
        match self.buffer.try_detach() {
            Ok((buffer, recovery)) => Ok((
                GuardedDetached {
                    buffer,
                    _lease: Arc::clone(&self.lease),
                },
                GuardedRecovery {
                    recovery,
                    lease: self.lease,
                },
            )),
            Err(failure) => {
                let (error, buffer, progress) = failure.into_parts();
                Err(pi_async_fs::BufferFailure::new(
                    error,
                    Self {
                        buffer,
                        lease: self.lease,
                    },
                    progress,
                ))
            }
        }
    }

    fn recover_from_detached(detached: Self::Detached, recovery: Self::Recovery) -> Self {
        Self {
            buffer: B::recover_from_detached(detached.buffer, recovery.recovery),
            lease: recovery.lease,
        }
    }
}

struct AppendCommitGuard<'a> {
    // 正数为当前活动结构 ID；负数表示本 owner 已失效。
    // 提交失败或取消时需要标记失效的 owner 状态。
    active_id: &'a AtomicI64,
    // 是否在离开作用域时将 owner 标为失效；仅提交成功解除。
    armed: bool,
}

impl<'a> AppendCommitGuard<'a> {
    fn new(active_id: &'a AtomicI64) -> Self {
        Self {
            active_id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for AppendCommitGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.active_id.store(-1, Ordering::Release);
        }
    }
}

struct ExclusiveMmap(());

impl ExclusiveMmap {
    /// # Safety
    /// Files mapped with this token must meet the public build_mmap lifetime contract.
    #[allow(unsafe_code)]
    unsafe fn new() -> Self {
        Self(())
    }

    #[allow(unsafe_code)]
    async fn map(
        &self,
        file: &pi_async_fs::LocalFile,
        len: u64,
    ) -> pi_result::Result<pi_async_fs::ReadMmapHandle> {
        if isize::try_from(len).is_err() {
            return Err(kind_error(pi_result::ErrorKind::ResourceExhausted));
        }
        let range = pi_async_fs::MmapRange::new(0, len)
            .map_err(|_| kind_error(pi_result::ErrorKind::InvalidInput))?;
        // SAFETY: Only build_mmap can establish this token. It requires exclusive
        // access even during cancellation cleanup; recovery drops mappings before truncating.
        unsafe { file.map_read_only_uncoordinated(range).await }
    }
}

// 预检与交付复用同一个段级解码器；活动段始终用 Verify。
enum RecoveryDecoder<'a, B> {
    Verify(&'a dyn BlockDecoder<Block = B>),
    Skip(&'a dyn crate::format::CrcSkippableBlockDecoder<Block = B>),
}

impl<B: AsRef<[u8]> + Clone + Send + Sync + 'static> BlockDecoder for RecoveryDecoder<'_, B> {
    type Block = B;

    fn decode_forward<'a>(
        &self,
        input: &'a [u8],
    ) -> pi_result::Result<crate::format::DecodedBlock<'a>> {
        match self {
            Self::Verify(decoder) => decoder.decode_forward(input),
            Self::Skip(decoder) => decoder.decode_forward_without_crc(input),
        }
    }

    fn decode_backward<'a>(
        &self,
        input: &'a [u8],
    ) -> pi_result::Result<crate::format::DecodedBlock<'a>> {
        match self {
            Self::Verify(decoder) => decoder.decode_backward(input),
            Self::Skip(decoder) => decoder.decode_backward_without_crc(input),
        }
    }

    fn find_last_complete(&self, input: &[u8]) -> pi_result::Result<Option<usize>> {
        match self {
            Self::Verify(decoder) => decoder.find_last_complete(input),
            Self::Skip(decoder) => decoder.find_last_complete_without_crc(input),
        }
    }
}

impl<L> FileAppendLogBuilder<L> {
    pub(super) fn new_inner(root: impl Into<PathBuf>, layout: L) -> Self {
        Self {
            root: root.into(),
            layout,
            closed_segment_crc: ClosedSegmentCrc::Verify,
            namespace: LocalFileNamespace::new(),
        }
    }

    pub(super) fn with_closed_segment_crc_inner(mut self, policy: ClosedSegmentCrc) -> Self {
        self.closed_segment_crc = policy;
        self
    }

    fn closed_segment_decoder<'a, D: BlockDecoder>(
        &self,
        decoder: &'a D,
    ) -> pi_result::Result<RecoveryDecoder<'a, D::Block>> {
        match self.closed_segment_crc {
            ClosedSegmentCrc::Verify => Ok(RecoveryDecoder::Verify(decoder)),
            ClosedSegmentCrc::Skip => decoder
                .as_crc_skippable()
                .map(RecoveryDecoder::Skip)
                .ok_or_else(|| kind_error(pi_result::ErrorKind::Unsupported)),
        }
    }

    #[allow(unsafe_code)]
    pub(super) async unsafe fn build_mmap_inner<D, V>(
        self,
        decoder: &D,
        order: ReadOrder,
        visitor: &mut V,
    ) -> pi_result::Result<BuildResult<FileAppendLog<L>>>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone,
        D: BlockDecoder,
        V: AppendLogVisitor + Send,
    {
        // SAFETY: The caller guarantees the public build_mmap lifetime contract.
        Self::build_recovery(
            self,
            decoder,
            order,
            visitor,
            Some(unsafe { ExclusiveMmap::new() }),
        )
        .await
    }
}

impl<L> FileAppendLogBuilder<L> {
    #[allow(unsafe_code)]
    pub(super) async unsafe fn build_streaming_inner<V>(
        self,
        order: ReadOrder,
        visitor: &mut V,
    ) -> pi_result::Result<BuildResult<FileAppendLog<L>>>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone,
        V: StreamingLogVisitor + Send,
    {
        // SAFETY: The public unsafe entry guarantees exclusivity for recovery, cancellation
        // cleanup and the whole lifetime of the returned storage.
        let access = unsafe { ExclusiveMmap::new() };
        Self::build_streaming_recovery(self, order, visitor, access).await
    }

    // 与 build_recovery 共用发现、活动段初始化、遍历、停止和 owner 构造；差异是只走映射
    // 交付，且访问器换成 StreamingLogVisitor，因此保留为独立编排而不是塞入同一函数。
    async fn build_streaming_recovery<V>(
        this: FileAppendLogBuilder<L>,
        order: ReadOrder,
        visitor: &mut V,
        access: ExclusiveMmap,
    ) -> pi_result::Result<BuildResult<FileAppendLog<L>>>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone,
        V: StreamingLogVisitor + Send,
    {
        // Streaming has no injected decoder; it always uses the default V1 codec.
        let codec = crate::format::DefaultBlockCodec::default();
        let closed_decoder = this.closed_segment_decoder(&codec)?;
        let active_decoder = RecoveryDecoder::Verify(&codec);
        if !this.root.is_absolute() {
            return Err(kind_error(pi_result::ErrorKind::InvalidInput));
        }
        validate_layout_paths_for_id(&this.root, &this.layout, 1)?;
        let _operation = Arc::new(async_lock::Mutex::new(())).lock_arc().await;
        async {
            if let Err(failure) = this.namespace.create_dir_all(&this.root).await {
                return Err(failure.into_parts().0);
            }
            let discovered = discover(&this.namespace, &this.root, &this.layout).await?;
            let discovered_active_id = match discovered.active_id {
                Some(id) => id,
                None => {
                    let id = discovered.max_id.checked_add(1).unwrap_or(1);
                    validate_layout_paths_for_id(&this.root, &this.layout, id)?;
                    let path = this.layout.segment_name(&id);
                    let mut file =
                        match create_new(&this.namespace, &path, FileAccessMode::Append).await {
                            CreateOutcome::Created(file) => file,
                            CreateOutcome::Failed { error, evidence } => {
                                return Err(match evidence {
                                    CreateTargetEvidence::NotCreatedByOperation
                                        if error.classify_error_kind()
                                            == pi_result::ErrorKind::AlreadyExists =>
                                    {
                                        kind_error(pi_result::ErrorKind::Conflict)
                                    }
                                    _ => error,
                                });
                            }
                        };
                    file.flush(FileFlushMode::DataAndMetadata).await?;
                    id
                }
            };
            let active_id = discovered_active_id;
            let active_atomic = i64::try_from(active_id)
                .ok()
                .filter(|id| *id > 0)
                .ok_or_else(|| kind_error(pi_result::ErrorKind::ResourceExhausted))?;

            let recovered_ids = discovered.closed_ids.clone();
            let mut structures = recovered_ids.clone();
            structures.push(active_id);
            structures.sort_unstable();
            let structure_count = structures.len();
            let mut stopped = false;
            for position in 0..structure_count {
                let structure_index = if matches!(order, ReadOrder::Forward) {
                    position
                } else {
                    structure_count - position - 1
                };
                let id = structures[structure_index];
                let is_active = id == active_id;
                // 停止历史读取不影响取得可写 owner 所必需的活动段恢复。
                if stopped && !is_active {
                    continue;
                }
                validate_layout_paths_for_id(&this.root, &this.layout, id)?;
                let path = this.layout.segment_name(&id);
                let decoder = if is_active {
                    &active_decoder
                } else {
                    &closed_decoder
                };
                let segment = MappedSegment {
                    namespace: &this.namespace,
                    path: &path,
                    access: &access,
                    key: structure_key(id),
                    active: is_active,
                };
                stopped |= segment
                    .recover_streaming(decoder, order, (!stopped).then_some(&mut *visitor))
                    .await?;
            }

            let owner = Arc::new(OwnerToken);
            let storage = FileAppendLog {
                root: this.root,
                layout: this.layout,
                active_id: AtomicI64::new(active_atomic),
                owner: Arc::clone(&owner),
                operation: Arc::new(async_lock::Mutex::new(())),
                namespace: this.namespace,
            };
            let recovered_closed = recovered_ids
                .into_iter()
                .map(|structure_id| FileClosed {
                    owner: Arc::clone(&owner),
                    structure_id,
                    structure_key: structure_key(structure_id),
                })
                .collect();
            Ok(BuildResult {
                storage,
                recovered_closed,
            })
        }
        .await
    }

    pub(super) async fn build_inner<D, V>(
        self,
        decoder: &D,
        order: ReadOrder,
        visitor: &mut V,
    ) -> pi_result::Result<BuildResult<FileAppendLog<L>>>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone,
        D: BlockDecoder,
        V: AppendLogVisitor + Send,
    {
        Self::build_recovery(self, decoder, order, visitor, None).await
    }

    async fn build_recovery<D, V>(
        this: FileAppendLogBuilder<L>,
        decoder: &D,
        order: ReadOrder,
        visitor: &mut V,
        mmap: Option<ExclusiveMmap>,
    ) -> pi_result::Result<BuildResult<FileAppendLog<L>>>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone,
        D: BlockDecoder,
        V: AppendLogVisitor + Send,
    {
        let closed_decoder = this.closed_segment_decoder(decoder)?;
        let active_decoder = RecoveryDecoder::Verify(decoder);
        if !this.root.is_absolute() {
            return Err(kind_error(pi_result::ErrorKind::InvalidInput));
        }
        validate_layout_paths_for_id(&this.root, &this.layout, 1)?;
        let _operation = Arc::new(async_lock::Mutex::new(())).lock_arc().await;
        async {
            if let Err(failure) = this.namespace.create_dir_all(&this.root).await {
                return Err(failure.into_parts().0);
            }
            let discovered = discover(&this.namespace, &this.root, &this.layout).await?;
            let discovered_active_id = match discovered.active_id {
                Some(id) => id,
                None => {
                    let id = discovered.max_id.checked_add(1).unwrap_or(1);
                    validate_layout_paths_for_id(&this.root, &this.layout, id)?;
                    let path = this.layout.segment_name(&id);
                    let mut file =
                        match create_new(&this.namespace, &path, FileAccessMode::Append).await {
                            CreateOutcome::Created(file) => file,
                            CreateOutcome::Failed { error, evidence } => {
                                return Err(match evidence {
                                    CreateTargetEvidence::NotCreatedByOperation
                                        if error.classify_error_kind()
                                            == pi_result::ErrorKind::AlreadyExists =>
                                    {
                                        kind_error(pi_result::ErrorKind::Conflict)
                                    }
                                    _ => error,
                                });
                            }
                        };
                    file.flush(FileFlushMode::DataAndMetadata).await?;
                    id
                }
            };
            let active_id = discovered_active_id;
            let active_atomic = i64::try_from(active_id)
                .ok()
                .filter(|id| *id > 0)
                .ok_or_else(|| kind_error(pi_result::ErrorKind::ResourceExhausted))?;

            let recovered_ids = discovered.closed_ids.clone();
            let mut structures = recovered_ids.clone();
            structures.push(active_id);
            structures.sort_unstable();
            let structure_count = structures.len();
            let mut stopped = false;
            for position in 0..structure_count {
                let structure_index = if matches!(order, ReadOrder::Forward) {
                    position
                } else {
                    structure_count - position - 1
                };
                let id = structures[structure_index];
                let is_active = id == active_id;
                // 停止历史读取不影响取得可写 owner 所必需的活动段恢复。
                if stopped && !is_active {
                    continue;
                }
                validate_layout_paths_for_id(&this.root, &this.layout, id)?;
                let path = this.layout.segment_name(&id);
                let decoder = if is_active {
                    &active_decoder
                } else {
                    &closed_decoder
                };
                if let Some(access) = &mmap {
                    let segment = MappedSegment {
                        namespace: &this.namespace,
                        path: &path,
                        access,
                        key: structure_key(id),
                        active: is_active,
                    };
                    stopped |= segment
                        .recover(decoder, order, (!stopped).then_some(&mut *visitor))
                        .await?;
                    continue;
                }
                let bytes = read_structure(&this.namespace, &path, decoder, is_active).await?;
                if !stopped {
                    let key = structure_key(id);
                    stopped = if is_active && bytes.is_empty() {
                        visitor.visit_empty_active(&key)?
                    } else {
                        visit_structure(&bytes, &key, decoder, order, visitor)?
                    };
                }
            }

            let owner = Arc::new(OwnerToken);
            let storage = FileAppendLog {
                root: this.root,
                layout: this.layout,
                active_id: AtomicI64::new(active_atomic),
                owner: Arc::clone(&owner),
                operation: Arc::new(async_lock::Mutex::new(())),
                namespace: this.namespace,
            };
            let recovered_closed = recovered_ids
                .into_iter()
                .map(|structure_id| FileClosed {
                    owner: Arc::clone(&owner),
                    structure_id,
                    structure_key: structure_key(structure_id),
                })
                .collect();
            Ok(BuildResult {
                storage,
                recovered_closed,
            })
        }
        .await
    }
}

impl<L> FileAppendLog<L> {
    pub(super) async fn append_inner<'a, B>(
        this: &'a FileAppendLog<L>,
        block: B,
        options: crate::AppendOptions,
    ) -> pi_result::Result<u64>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone + Send + Sync,
        B: pi_async_fs::DetachableWriteBuffer + Send + 'a,
        B::Detached: Send,
        B::Recovery: Send + 'a,
    {
        async {
            if block.as_ref().is_empty() {
                return Err(kind_error(pi_result::ErrorKind::InvalidInput));
            }
            let operation = Arc::clone(&this.operation);
            let lease = Arc::new(OperationLease {
                _guard: operation.lock_arc().await,
            });
            this.ensure_ready().await?;
            let path = this.active_path()?;
            let mut file = this.open_active_append(&path).await?;
            let mut guard = AppendCommitGuard::new(&this.active_id);
            let guarded = GuardedWriteBuffer {
                buffer: block,
                lease: Arc::clone(&lease),
            };
            if let Err(failure) = file.append(guarded).await {
                return Err(failure.into_parts().0);
            }
            if options.durable {
                file.flush(FileFlushMode::DataAndMetadata).await?;
            }
            let size = file.byte_len().await?;
            guard.disarm();
            Ok(size)
        }
        .await
    }

    pub(super) async fn append_stream_inner<'a, S, B>(
        this: &'a FileAppendLog<L>,
        stream: S,
        options: crate::AppendOptions,
    ) -> pi_result::Result<u64>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone + Send + Sync,
        S: Stream<Item = pi_result::Result<B>> + Send + 'a,
        B: pi_async_fs::DetachableWriteBuffer + Send + 'a,
        B::Detached: Send,
        B::Recovery: Send + 'a,
    {
        async {
            let operation = Arc::clone(&this.operation);
            let lease = Arc::new(OperationLease {
                _guard: operation.lock_arc().await,
            });
            this.ensure_ready().await?;
            let mut stream = std::pin::pin!(stream);
            let first = loop {
                match std::future::poll_fn(|context| stream.as_mut().poll_next(context)).await {
                    Some(Ok(block)) if !block.as_ref().is_empty() => break block,
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return Err(error),
                    None => return Err(kind_error(pi_result::ErrorKind::InvalidInput)),
                }
            };
            let path = this.active_path()?;
            let mut file = this.open_active_append(&path).await?;
            let first = GuardedWriteBuffer {
                buffer: first,
                lease: Arc::clone(&lease),
            };
            let mut guard = AppendCommitGuard::new(&this.active_id);
            if let Err(failure) = file.append(first).await {
                return Err(failure.into_parts().0);
            }
            while let Some(item) =
                std::future::poll_fn(|context| stream.as_mut().poll_next(context)).await
            {
                let block = item?;
                if block.as_ref().is_empty() {
                    continue;
                }
                let block = GuardedWriteBuffer {
                    buffer: block,
                    lease: Arc::clone(&lease),
                };
                if let Err(failure) = file.append(block).await {
                    return Err(failure.into_parts().0);
                }
            }
            if options.durable {
                file.flush(FileFlushMode::DataAndMetadata).await?;
            }
            let size = file.byte_len().await?;
            guard.disarm();
            Ok(size)
        }
        .await
    }

    pub(super) async fn rotate_inner(
        this: &FileAppendLog<L>,
    ) -> pi_result::Result<Option<FileClosed>>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone + Send + Sync,
    {
        // 与追加共用操作锁，整个刷新、创建和发布过程不能与同 owner 的写入交错。
        let _operation = this.operation.lock().await;
        this.ensure_ready().await?;
        let active_id = this.active_id()?;
        let active_path = this.active_path()?;
        let length = async {
            let mut file = this.open_active_append(&active_path).await?;
            file.flush(FileFlushMode::DataAndMetadata).await?;
            file.byte_len().await
        }
        .await;
        let length = match length {
            Ok(length) => length,
            Err(error) => {
                this.invalidate();
                return Err(error);
            }
        };
        // 即使当前身份已到上限，空结构也无需分配下一身份；仍先完成刷新屏障。
        if length == 0 {
            return Ok(None);
        }

        let next_id = active_id
            .checked_add(1)
            .ok_or_else(|| kind_error(pi_result::ErrorKind::ResourceExhausted))?;
        // 此校验先检查后端正 i64 范围，再调用 Layout 能力，最后才执行无 Result 命名。
        // 耗尽或布局预检失败尚未创建文件，不改变 owner 的可用状态。
        validate_layout_paths_for_id(&this.root, &this.layout, next_id)?;
        let next_atomic = i64::try_from(next_id)
            .map_err(|_| kind_error(pi_result::ErrorKind::ResourceExhausted))?;
        let next_path = this.layout.segment_name(&next_id);
        match create_new(&this.namespace, &next_path, FileAccessMode::Append).await {
            CreateOutcome::Created(mut file) => {
                if let Err(error) = file.flush(FileFlushMode::DataAndMetadata).await {
                    this.invalidate();
                    return Err(error);
                }
                // 最后一个 await 已完成；同步发布 active 并返回绑定本 owner 的精确旧身份。
                // 不添加取消 guard：创建或刷新期间取消仍保留原有的不确定结果语义。
                this.active_id.store(next_atomic, Ordering::Release);
                Ok(Some(FileClosed {
                    owner: Arc::clone(&this.owner),
                    structure_id: active_id,
                    structure_key: structure_key(active_id),
                }))
            }
            CreateOutcome::Failed { error, .. } => {
                // 保留底层错误及原失效语义，不覆盖冲突目标，也不回滚可能已创建的资源。
                this.invalidate();
                Err(error)
            }
        }
    }

    pub(super) async fn archive_inner(
        this: &FileAppendLog<L>,
        closed: FileClosed,
        prefix: Option<&str>,
        suffix: Option<&str>,
    ) -> pi_result::Result<()>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone + Send + Sync,
    {
        // 与追加和轮转串行；授权失败不能触发布局命名，也不能使本 owner 失效。
        let _operation = this.operation.lock().await;
        if !Arc::ptr_eq(&this.owner, &closed.owner) {
            return Err(kind_error(pi_result::ErrorKind::InvalidInput));
        }
        if this.active_id()? == closed.structure_id {
            return Err(kind_error(pi_result::ErrorKind::InvalidInput));
        }
        validate_layout_paths_for_id(&this.root, &this.layout, closed.structure_id)?;
        let source = this.layout.segment_name(&closed.structure_id);
        let target = this
            .layout
            .archive_name_with_affixes(&closed.structure_id, prefix, suffix)?;
        validate_direct_path(&this.root, &target)?;

        let source_exists = this.namespace.try_exists(&source).await?;
        // 同路径成功只表示源存在，不改变名称、恢复分类或稳定 key。
        if source == target {
            return if source_exists {
                Ok(())
            } else {
                Err(kind_error(pi_result::ErrorKind::NotFound))
            };
        }
        let target_exists = this.namespace.try_exists(&target).await?;
        match (source_exists, target_exists) {
            (true, true) => Err(kind_error(pi_result::ErrorKind::Conflict)),
            (false, false) => Err(kind_error(pi_result::ErrorKind::NotFound)),
            // 只检查本组参数目标；不搜索其它修饰名，也不比较文件内容。
            (false, true) => Ok(()),
            (true, false) => match this.namespace.rename(&source, &target).await {
                Ok(()) => Ok(()),
                Err(failure) => {
                    let (error, evidence) = failure.into_parts();
                    // 明确提交证据优先于收尾错误；未知结果不伪装成功或自动重试。
                    // rename 不证明父目录掉电耐久，也不进行反向补偿。
                    match evidence {
                        pi_async_fs::RenameCommitEvidence::RenamedByOperation => Ok(()),
                        _ => Err(error),
                    }
                }
            },
        }
    }
}

async fn discover<L>(
    // 本地文件资源范围与 I/O 语境，不提供跨 owner 协调。
    namespace: &LocalFileNamespace,
    // 本 owner 独占的绝对根目录；生命周期内保持稳定。
    root: &Path,
    // 物理结构身份与资源名称的映射策略。
    layout: &L,
) -> pi_result::Result<Discovered>
where
    L: Layout<StructureId = u64, Name = PathBuf>,
{
    let stream = namespace.read_dir(root.to_path_buf()).await?;
    let mut stream = std::pin::pin!(stream);
    let mut segment_ids = Vec::new();
    let mut max_id = 0;
    while let Some(entry) = std::future::poll_fn(|context| stream.as_mut().poll_next(context)).await
    {
        let path = entry?.locator;
        if let Some(id) = layout.parse_segment_name(&path) {
            validate_layout_paths_for_id(root, layout, id)?;
            if segment_ids.contains(&id) {
                return Err(kind_error(pi_result::ErrorKind::Conflict));
            }
            segment_ids.push(id);
            max_id = max_id.max(id);
        } else if layout.parse_archive_name(&path).is_some() {
            // 归档不参与正常恢复或下一 ID 的分配。
        }
    }
    segment_ids.sort_unstable();
    segment_ids.dedup();
    let active_id = segment_ids.last().copied();
    let closed_ids = segment_ids
        .into_iter()
        .filter(|id| Some(*id) != active_id)
        .collect();
    Ok(Discovered {
        active_id,
        closed_ids,
        max_id,
    })
}

struct MappedSegment<'a> {
    // 本地文件 I/O 语境。
    namespace: &'a LocalFileNamespace,
    // 本次恢复的段路径。
    path: &'a Path,
    // 本次 build 的文件独占承诺。
    access: &'a ExclusiveMmap,
    // 回调借用的稳定段 key。
    key: String,
    // 只有活动段允许修复尾部。
    active: bool,
}

impl MappedSegment<'_> {
    async fn recover<D: BlockDecoder, V: AppendLogVisitor>(
        &self,
        decoder: &D,
        order: ReadOrder,
        visitor: Option<&mut V>,
    ) -> pi_result::Result<bool> {
        use crate::scan::{BlockScanner, TailMode};

        let file = self
            .namespace
            .open(&self.path.to_path_buf(), FileAccessMode::ReadMmap)
            .await?;
        let original_len = file.byte_len().await?;
        if original_len == 0 {
            return self.visit_empty(visitor);
        }
        let mapping = self.access.map(&file, original_len).await?;
        let tail = if self.active {
            TailMode::RecoverActive
        } else {
            TailMode::Strict
        };
        let scanner = BlockScanner::new(decoder, mapping.as_bytes(), order, tail)?;
        let valid_end = scanner.boundary().valid_end;
        if valid_end == mapping.as_bytes().len() {
            return self.deliver(scanner, visitor);
        }

        // Windows 截断前必须释放映射，且后续回调只能读取截断后的有效范围。
        drop(mapping);
        drop(file);
        let recovered_len = u64::try_from(valid_end)
            .map_err(|_| kind_error(pi_result::ErrorKind::ResourceExhausted))?;
        truncate_structure(self.namespace, self.path, original_len, recovered_len).await?;
        if recovered_len == 0 {
            return self.visit_empty(visitor);
        }
        if visitor.is_none() {
            return Ok(false);
        }
        let file = self
            .namespace
            .open(&self.path.to_path_buf(), FileAccessMode::ReadMmap)
            .await?;
        if file.byte_len().await? != recovered_len {
            return Err(kind_error(pi_result::ErrorKind::Conflict));
        }
        let mapping = self.access.map(&file, recovered_len).await?;
        let scanner = BlockScanner::new(decoder, mapping.as_bytes(), order, TailMode::Strict)?;
        self.deliver(scanner, visitor)
    }

    fn visit_empty<V: AppendLogVisitor>(&self, visitor: Option<&mut V>) -> pi_result::Result<bool> {
        match visitor {
            Some(visitor) if self.active => visitor.visit_empty_active(&self.key),
            _ => Ok(false),
        }
    }

    // 与 recover 共用映射、预检和修尾顺序；差异是交付改为异步流式回调。
    async fn recover_streaming<D: BlockDecoder, V: StreamingLogVisitor>(
        &self,
        decoder: &D,
        order: ReadOrder,
        visitor: Option<&mut V>,
    ) -> pi_result::Result<bool> {
        use crate::scan::{BlockScanner, TailMode};

        let file = self
            .namespace
            .open(&self.path.to_path_buf(), FileAccessMode::ReadMmap)
            .await?;
        let original_len = file.byte_len().await?;
        if original_len == 0 {
            return self.visit_empty_streaming(visitor).await;
        }
        let mapping = self.access.map(&file, original_len).await?;
        let tail = if self.active {
            TailMode::RecoverActive
        } else {
            TailMode::Strict
        };
        let scanner = BlockScanner::new(decoder, mapping.as_bytes(), order, tail)?;
        let valid_end = scanner.boundary().valid_end;
        if valid_end == mapping.as_bytes().len() {
            return self.deliver_streaming(scanner, visitor).await;
        }

        // Windows 截断前必须释放映射，且后续回调只能读取截断后的有效范围。
        drop(mapping);
        drop(file);
        let recovered_len = u64::try_from(valid_end)
            .map_err(|_| kind_error(pi_result::ErrorKind::ResourceExhausted))?;
        truncate_structure(self.namespace, self.path, original_len, recovered_len).await?;
        if recovered_len == 0 {
            return self.visit_empty_streaming(visitor).await;
        }
        if visitor.is_none() {
            return Ok(false);
        }
        let file = self
            .namespace
            .open(&self.path.to_path_buf(), FileAccessMode::ReadMmap)
            .await?;
        if file.byte_len().await? != recovered_len {
            return Err(kind_error(pi_result::ErrorKind::Conflict));
        }
        let mapping = self.access.map(&file, recovered_len).await?;
        let scanner = BlockScanner::new(decoder, mapping.as_bytes(), order, TailMode::Strict)?;
        self.deliver_streaming(scanner, visitor).await
    }

    async fn visit_empty_streaming<V: StreamingLogVisitor>(
        &self,
        visitor: Option<&mut V>,
    ) -> pi_result::Result<bool> {
        match visitor {
            Some(visitor) if self.active => visitor.visit_empty_active(&self.key).await,
            _ => Ok(false),
        }
    }

    async fn deliver_streaming<D: BlockDecoder, V: StreamingLogVisitor>(
        &self,
        mut scanner: crate::scan::BlockScanner<'_, D>,
        visitor: Option<&mut V>,
    ) -> pi_result::Result<bool> {
        let Some(visitor) = visitor else {
            return Ok(false);
        };
        let end = scanner.boundary().valid_end;
        while let Some(located) = scanner.next_block()? {
            let block = located.block;
            let context = BlockVisitContext {
                structure_key: &self.key,
                block_seq: block.block_seq(),
                is_first_in_structure: located.offset == 0,
                is_last_in_structure: located.offset + block.encoded_len() == end,
            };
            // 扫描已按当前段策略校验此块，无需再读余量。
            let mut reader = MappedBlockReader::new(block.payload());
            let pending = visitor.decode_block(context, &mut reader).await?;
            if visitor.commit_block(pending).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn deliver<D: BlockDecoder, V: AppendLogVisitor>(
        &self,
        mut scanner: crate::scan::BlockScanner<'_, D>,
        visitor: Option<&mut V>,
    ) -> pi_result::Result<bool> {
        let Some(visitor) = visitor else {
            return Ok(false);
        };
        let end = scanner.boundary().valid_end;
        while let Some(located) = scanner.next_block()? {
            if visitor.visit(
                located.block.encoded(),
                BlockVisitContext {
                    structure_key: &self.key,
                    block_seq: located.block.block_seq(),
                    is_first_in_structure: located.offset == 0,
                    is_last_in_structure: located.offset + located.block.encoded_len() == end,
                },
            )? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// 当前日志块 payload 的只读视图；读取只复制到调用方缓冲，不接触文件或映射状态。
struct MappedBlockReader<'a> {
    // 已按当前段策略完成校验的块 payload，来自本次恢复的稳定映射。
    payload: &'a [u8],
    // 已交付字节数，保持不超过 payload 长度。
    cursor: usize,
}

impl<'a> MappedBlockReader<'a> {
    fn new(payload: &'a [u8]) -> Self {
        Self { payload, cursor: 0 }
    }
}

impl StreamingBlockReader for MappedBlockReader<'_> {
    fn read<'b>(
        &'b mut self,
        buf: &'b mut [u8],
    ) -> impl core::future::Future<Output = pi_result::Result<usize>> + Send + 'b {
        // 切片复制在单次 poll 内完成，不存在可被取消的在途读取，也不推进越过块尾。
        let remaining = &self.payload[self.cursor..];
        let read_len = remaining.len().min(buf.len());
        buf[..read_len].copy_from_slice(&remaining[..read_len]);
        self.cursor += read_len;
        core::future::ready(Ok(read_len))
    }
}

// build 调用方必须独占 namespace；EOF 与长度复核只检测意外受管变化，不能防御
// 不合作的同长度路径替换。Truncate 资源由 pi_async_fs 绑定打开时的稳定身份。
async fn read_structure<B: AsRef<[u8]> + Clone + Send + Sync + 'static>(
    // 本地文件资源范围与 I/O 语境，不提供跨 owner 协调。
    namespace: &LocalFileNamespace,
    path: &Path,
    decoder: &RecoveryDecoder<'_, B>,
    active: bool,
) -> pi_result::Result<Vec<u8>> {
    let mut file = namespace
        .open(&path.to_path_buf(), FileAccessMode::Read)
        .await?;
    let original_len = file.byte_len().await?;
    let read_limit = original_len
        .checked_add(1)
        .and_then(|length| usize::try_from(length).ok())
        .ok_or_else(|| kind_error(pi_result::ErrorKind::ResourceExhausted))?;
    let mut bytes = Vec::new();
    let outcome = file
        .read_to_end(&mut bytes, ReadGrowthLimit::new(read_limit))
        .await?;
    drop(file);
    if !outcome.is_end_of_file() || bytes.len() as u64 != original_len {
        return Err(kind_error(pi_result::ErrorKind::Conflict));
    }

    if !active && matches!(decoder, RecoveryDecoder::Skip(_)) {
        // 关闭段 Skip 直接预检整段，避免用候选尾界截短输入。
        use crate::scan::{BlockScanner, TailMode};
        BlockScanner::new(decoder, &bytes, ReadOrder::Forward, TailMode::Strict)?;
        return Ok(bytes);
    }

    let boundary = match decoder.find_last_complete(&bytes)? {
        Some(end) => end,
        None if bytes.is_empty() => return Ok(bytes),
        None if active => 0,
        None => return Err(kind_error(pi_result::ErrorKind::Corrupted)),
    };
    if boundary > bytes.len() {
        return Err(kind_error(pi_result::ErrorKind::Corrupted));
    }
    // 先验证连续前缀；活动段必须在截断前发现中间损坏。
    validate_structure(&bytes[..boundary], decoder)?;
    if boundary < bytes.len() {
        if !active {
            return Err(kind_error(pi_result::ErrorKind::Corrupted));
        }
        truncate_structure(namespace, path, original_len, boundary as u64).await?;
        bytes.truncate(boundary);
    }
    Ok(bytes)
}

async fn truncate_structure(
    // 本地文件资源范围与 I/O 语境，不提供跨 owner 协调。
    namespace: &LocalFileNamespace,
    path: &Path,
    original_len: u64,
    recovered_len: u64,
) -> pi_result::Result<()> {
    let mut file = namespace
        .open(&path.to_path_buf(), FileAccessMode::Truncate)
        .await?;
    if file.byte_len().await? != original_len {
        return Err(kind_error(pi_result::ErrorKind::Conflict));
    }
    file.truncate(recovered_len).await?;
    file.flush(FileFlushMode::DataAndMetadata).await?;
    Ok(())
}

enum CreateOutcome {
    // 独占创建成功，载荷是本次创建的文件资源。
    Created(
        // 本次创建并由调用方继续刷新或写入的文件。
        pi_async_fs::LocalFile,
    ),
    // 底层失败并附带提交证据；错误不等于未生效。
    Failed {
        // 独占创建失败时底层返回的原始错误；不单凭错误判断是否创建。
        error: pi_result::Error,
        // 本次创建对目标资源的提交证据，用于区分未创建与可能已创建。
        evidence: CreateTargetEvidence,
    },
}

async fn create_new(
    // 本地文件资源范围与 I/O 语境，不提供跨 owner 协调。
    namespace: &LocalFileNamespace,
    path: &Path,
    access: FileAccessMode,
) -> CreateOutcome {
    match namespace.create_new(&path.to_path_buf(), access).await {
        Ok(file) => CreateOutcome::Created(file),
        Err(failure) => {
            let (error, evidence) = failure.into_parts();
            CreateOutcome::Failed { error, evidence }
        }
    }
}

fn validate_structure<D: BlockDecoder>(bytes: &[u8], decoder: &D) -> pi_result::Result<()> {
    let mut offset = 0;
    while offset < bytes.len() {
        let decoded = decoder.decode_forward(&bytes[offset..])?;
        if decoded.encoded_len() == 0 || decoded.encoded_len() > bytes.len() - offset {
            return Err(kind_error(pi_result::ErrorKind::Corrupted));
        }
        offset = offset
            .checked_add(decoded.encoded_len())
            .ok_or_else(|| kind_error(pi_result::ErrorKind::Corrupted))?;
    }
    Ok(())
}

fn visit_structure<D, V>(
    bytes: &[u8],
    // 至少八位十进制稳定 key，不含路径或归档修饰。
    structure_key: &str,
    decoder: &D,
    order: ReadOrder,
    visitor: &mut V,
) -> pi_result::Result<bool>
where
    D: BlockDecoder,
    V: AppendLogVisitor + Send,
{
    let mut ranges = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let decoded = decoder.decode_forward(&bytes[offset..])?;
        let next_offset = offset
            .checked_add(decoded.encoded_len())
            .ok_or_else(|| kind_error(pi_result::ErrorKind::Corrupted))?;
        ranges.push((offset, next_offset, decoded.block_seq()));
        offset = next_offset;
    }
    if matches!(order, ReadOrder::Backward) {
        ranges.reverse();
    }
    for (index, &(start, end, block_seq)) in ranges.iter().enumerate() {
        let is_backward = matches!(order, ReadOrder::Backward);
        let is_first = if is_backward {
            index + 1 == ranges.len()
        } else {
            index == 0
        };
        let is_last = if is_backward {
            index == 0
        } else {
            index + 1 == ranges.len()
        };
        if visitor.visit(
            &bytes[start..end],
            BlockVisitContext {
                structure_key,
                block_seq,
                is_first_in_structure: is_first,
                is_last_in_structure: is_last,
            },
        )? {
            return Ok(true);
        }
    }
    Ok(false)
}

impl<L> FileAppendLog<L> {
    fn active_id(&self) -> pi_result::Result<u64> {
        let value = self.active_id.load(Ordering::Acquire);
        if value <= 0 {
            return Err(kind_error(pi_result::ErrorKind::InvalidState));
        }
        u64::try_from(value).map_err(|_| kind_error(pi_result::ErrorKind::InvalidState))
    }

    fn invalidate(&self) {
        self.active_id.store(-1, Ordering::Release);
    }

    async fn ensure_ready(&self) -> pi_result::Result<()>
    where
        L: Layout<StructureId = u64, Name = PathBuf>,
    {
        let active_id = self.active_id()?;
        validate_layout_paths_for_id(&self.root, &self.layout, active_id)?;
        let path = self.layout.segment_name(&active_id);
        match self.namespace.try_exists(&path).await {
            Ok(true) => Ok(()),
            Ok(false) => {
                self.invalidate();
                Err(kind_error(pi_result::ErrorKind::InvalidState))
            }
            Err(error) => {
                self.invalidate();
                Err(error)
            }
        }
    }

    async fn open_active_append(&self, path: &Path) -> pi_result::Result<pi_async_fs::LocalFile> {
        match self
            .namespace
            .open(&path.to_path_buf(), FileAccessMode::Append)
            .await
        {
            Ok(file) => Ok(file),
            Err(error) => {
                self.invalidate();
                Err(error)
            }
        }
    }

    pub(super) fn active_path_impl(&self) -> pi_result::Result<PathBuf>
    where
        L: Layout<StructureId = u64, Name = PathBuf>,
    {
        let id = self.active_id()?;
        validate_layout_paths_for_id(&self.root, &self.layout, id)?;
        Ok(self.layout.segment_name(&id))
    }
}

fn kind_error(kind: pi_result::ErrorKind) -> pi_result::Error {
    pi_result::error_stack::Report::new(kind)
}
