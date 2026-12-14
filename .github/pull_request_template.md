## Problem

<!-- What is wrong or missing? Link the issue if one exists. -->

## Approach

<!-- How does this change solve it? Note any trade-offs. -->

## Testing

<!-- Commands you ran and the scenarios you checked. -->

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
node --check src\web\app.js
```

## Checklist

- [ ] The public plane remains read-only.
- [ ] The archive layout and lock format stay compatible.
- [ ] No model output writes directly to the archive.
- [ ] Tests cover the change.
- [ ] Docs, help text and CHANGELOG are updated when behavior changes.
- [ ] No tokens, personal paths or archive contents are included.