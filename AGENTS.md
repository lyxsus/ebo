# Repository instructions

## Ebo formatting

Always run `.githooks/pre-commit --write` from the repository root after
editing Ebo and before committing. It applies `ebo fmt` to all tracked and
non-ignored untracked .ebo sources. Preserve frozen evidence and deliberate
syntax-error fixtures. Report parse failures and fix affected source before
staging. Review the diff and stage only intended changes.

Only commit formatted Ebo. Enable the hook in each clone with
`git config --local core.hooksPath .githooks` and keep Python 3 and `ebo` on
PATH. Run `git hook run pre-commit` to check staged content, including partial
staging. Never bypass a failed check.
