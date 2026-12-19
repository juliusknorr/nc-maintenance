# nc-maintenance

Read-only Rust CLI for reviewing Nextcloud app maintenance across repositories.
Requires Rust with Cargo (edition 2024) and an authenticated GitHub CLI (`gh auth status`).

```sh
cargo run --locked -- status
cargo run --locked -- status --config apps.txt --json
```

The default config is apps.txt in the working directory. Each line contains
a GitHub repository, its development branch, then zero or more backport targets.
Blank lines and # comments are ignored.

```text
nextcloud/text main stable34 stable33
nextcloud/richdocuments main stable34 stable33
```

## Reading a report

- CI shows failed, timed out, startup failure and action-required GitHub Actions
  push runs at the branch tip among the latest 100 push runs. Zero runs means
  no coverage observed. Pending runs count toward the total. PR checks are excluded.
- Unreleased changes count commits before the first matching numeric X.Y.Z or
  vX.Y.Z tag in GitHub's branch history. Only the first 100 tags and 100 commits
  are scanned. This estimate includes merges and translations and may include
  side branches. A missing baseline appears as null in JSON. Tags do not
  confirm App Store publication.
- Backport suggestions use the latest 100 PRs across the repository. Merged
  development PRs with a fix prefix or bug label qualify, excluding fix(l10n)
  and fix(deps...) titles. An open or merged target PR with the same title or
  a backport/NUMBER/BRANCH source branch suppresses the suggestion.
  Check applicability and manual cherry-picks before acting.

JSON has reports and errors arrays. Findings exit successfully. Configuration
or GitHub errors exit nonzero. A failed repository is skipped and others continue.

Run `cargo test --locked` for offline fixture tests after fetching dependencies.
