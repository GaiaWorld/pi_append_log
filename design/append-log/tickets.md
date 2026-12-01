# 追加日志票据

契约锚点：本目录 concepts.md、design.md 与冻结的 src 公共符号；AL-NN 为稳定票据编号。当前项目采用两文档与壳芯结构，不要求额外索引、API/REQ 编号或 @api/@impl 标注。

定义/实现映射：src/file.rs → src/file_inner.rs，src/format.rs → src/format_inner.rs，src/scan.rs → src/scan_inner.rs；共享 trait 在 src/storage.rs。设计和公共壳冻结，业务仅修改芯和必要测试。测试、实现和审查角色均须接收此项目适配；测试配对使用 tests/<feature>_test.rs 声明面与 tests/support/<feature>_test_inner.rs 实现面，每个具名场景单次同名委托。执行遵循测试先行、独立测试审查、实现、独立功能审查，最终运行完整测试。

| 票据 | 说明 | 阻塞 |
| ---- | ---- | ---- |
| AL-01 | 交付：外部 decoder 可通过 DecodedBlock::new 创建非 V1 零拷贝视图；拒绝空 encoded、零序号及不属于 encoded 的 payload（包括同内容不同缓冲），允许边界内空子切片，原样保留 flags，由 decoder 自行负责格式和 CRC 校验。 | 无 |
| AL-02 | 交付：调用方可对单段稳定借用字节正反扫描，获得原始偏移与有效边界；构造全量验证连续有效前缀，Strict 要求整段有效，RecoverActive 丢弃损坏末块、半写或垃圾尾部，无完整块时有效末尾为零，中间损坏失败；支持非 V1 decoder 和非单调序号，失败不推进，耗尽稳定，不建块位置数组、不执行 I/O。 | AL-01 |
| AL-03 | 交付：用户可经安全布局预检 build 并恢复可追加日志；默认布局只接受 1..=99_999_999，超界返回 ResourceExhausted；后端在所有无 Result 命名前检查正 i64 身份域并调用 Layout 校验能力，再验证 root 直属合法路径，非法路径返回 InvalidInput，失败不产生超界命名或 I/O。保留自定义宽 ID 与至少八位不截断稳定 key。build 在独占绝对 root 下发现最大 segment 为 active、较小为 closed，允许缺号并忽略 archive 的恢复及 ID 分配；只恢复截断 active 尾部并必要刷新，已读 closed 或 active 保留前缀损坏失败，恢复后为空的 active 在遍历到达且 visitor 尚未停止时触发一次 visit_empty_active，visitor 成功停止后跳过未读 closed、仍完成 active 恢复，visitor 错误使 build 失败，成功返回新 owner 与 recovered_closed 并可继续追加。 | 无 |
| AL-04 | 交付：用户可轮转非空活动结构并获得绑定本 owner 的精确旧结构句柄；空结构刷新后优先返回 None，不检查下一 ID。非空时下一 ID 超出后端或 Layout 身份域返回 ResourceExhausted，owner 仍可追加，不调用超界命名、不创建九位默认文件；合法下一文件独占创建并刷新后同步发布 active，不隐式归档。保留创建/刷新错误语义及现有取消行为，不增加 rotate 取消保护。 | AL-03 |
| AL-05 | 交付：用户可显式归档本 owner 的非 active 结构，key 保持稳定；默认布局按 prefix + ID + suffix 字面组合，缺省为空前缀与 .archive，显式空串覆盖缺省，checkpoint- 与缺省后缀产生 checkpoint-00000001.archive；拒绝斜杠、反斜杠、路径前缀及平台非法名称，目标须为 root 直属路径，标准解析仅识别标准归档名。保留自定义 Layout 的默认 None/None 与显式修饰 Unsupported 兼容语义。经身份域前置校验和 owner/active 检查后，同路径源存在无操作成功、不存在 NotFound，重启仍按 segment 恢复；不同路径两者存在 Conflict、都不存在 NotFound、仅目标存在成功、仅源存在 rename，并遵循重命名提交证据。仅保证同组参数重试，重启使用 recovered_closed 新 owner 句柄，不搜索其他修饰目标、不新增身份元数据或内容比较；保留现有 Conflict、恢复及宽 ID 验收。 | AL-03、AL-04 |
| AL-06 | 交付：取消首个 chunk 前的 append_stream 测试只 build 一次并共享同一 Arc owner，验证取消后同一 owner 仍可追加，保留文件大小与字节断言及已有写入后取消失效覆盖；默认 codec 测试名称和注释准确表述 64 MiB，保留默认值与自定义上限断言。 | AL-03 |
