## Summary / 变更说明

<!-- What does this PR change and why? 请说明本 PR 改了什么以及为什么。 -->

## Related issue / 关联 Issue

Closes #

## Checklist / 自检清单

- [ ] I ran `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` locally and all pass. / 本地已通过 fmt、clippy 与全部测试。
- [ ] No new `unwrap()`, `expect()`, `panic!`, `todo!` or `unimplemented!()` were added outside tests, and no new `unsafe` was introduced without discussion. / 非测试代码未新增 panic 宏或未经讨论的 `unsafe`。
- [ ] Tests and documentation (`README.md` and `README.zh-CN.md` if user-facing behavior changed) were updated accordingly. / 已同步更新测试与中英文文档（若涉及用户可见行为）。
- [ ] No build artifacts, local `.cargo/config.toml` mirrors, or personal configs are included in the diff. / 未混入构建产物、本地镜像配置或个人配置文件。
