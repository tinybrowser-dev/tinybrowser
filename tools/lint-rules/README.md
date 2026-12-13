# ast-grep rules

`sgconfig.yml` at the repo root loads `tools/lint-rules`, one YAML file per rule, and the rule tests in `tools/lint-rule-tests`.

`tools/check lint` runs `ast-grep test --skip-snapshot-tests` and then `ast-grep scan`. A rule needs at least one `valid` and one `invalid` snippet in `<id>-test.yml`; the test checks that the invalid snippets match and the valid ones do not, without pinning diagnostic spans.

The `message` names the review reason a match is wrong. `note` explains the fix.

## Exceptions

Add the file or directory glob to the rule's `ignores` and the same glob to `metadata.ignore-reasons` with a one-line reason. Comments in this tree are reserved for `SAFETY:` notes and spec URLs, so the reason lives in metadata instead.

Keep an exemption narrow: a whole file hides new violations in it. When the underlying fix lands, delete the glob from both lists.
