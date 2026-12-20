# Contributing

Keep changes small and focused. Explain the user-visible behavior and include a regression test when the change affects scanning, backup, registry handling, or process control.

On Windows x64 with Rust stable MSVC and the Windows SDK:

```powershell
cargo fmt --all -- --check
cargo test --locked --release
```

Please do not include credentials, personal data, generated build output, or files from `target/` in a change.
