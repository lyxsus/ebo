# Repository instructions

## Ebo code style

- Name module test files `<module>.tests.ebo`. For example, use
  `dse-fobie-schema-patch.tests.ebo` for `dse-fobie-schema-patch.ebo`.
- Reserve spread imports for preludes such as `...std::prelude.` and
  `...std::rdf::prelude.`. For other modules, import only the names you use,
  for example `{ format, join } = std::text.`.

## Ebo formatting

Always run `.githooks/pre-commit --write` from the repository root after
editing Ebo and before committing. It applies `ebo fmt` to all tracked and
non-ignored untracked .ebo sources except generated `package.lock.ebo` files.
Preserve frozen evidence and deliberate syntax-error fixtures. Report parse failures and fix affected source before
staging. Review the diff and stage only intended changes.

Only commit formatted Ebo. Enable the hook in each clone with
`git config --local core.hooksPath .githooks` and keep Bash and `ebo` on
PATH. Run `git hook run pre-commit` to check staged content, including partial
staging. Never bypass a failed check.
