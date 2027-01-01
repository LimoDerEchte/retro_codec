---
name: release
description: Prepare and publish a new version of retro_codec and retro_codec_cli on crates.io. Only when the user asks for a release.
---

Committing, pushing and tagging each need the user's request. A pushed tag publishes, and a
version on crates.io can never be replaced.

1. **Version.** Patch: same bitstream, nothing removed from the API. Minor (while below
   1.0): new bitstream version or a breaking API change.
2. Set it in `Cargo.toml`, in `cli/Cargo.toml` and there also in the dependency
   `retro_codec`. For a minor version also in the examples in `README.md`
   (`grep -n 'version = "\|^retro_codec = ' README.md`).
3. Both changelogs. Say first whether the packets changed. `cli/CHANGELOG.md` gets an
   entry even if only the library changed.
4. `README.md`: the section "Measurements" says which version the numbers are from. Measure
   again if the change affects them.
5. Skill `check`. Everything has to pass.
6. Commit "Release X.Y.Z", push `main`, wait for CI:
   `gh run watch --exit-status $(gh run list --workflow ci.yml --branch main --limit 1 --json databaseId --jq '.[0].databaseId')`
7. Tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`. The workflow `Publish` runs CI
   again and uploads both packages, the library first.
8. Check that crates.io has both versions, and a few minutes later that docs.rs has built
   the documentation.

If a job hangs or fails for reasons outside of the repository, cancel it and use
`gh run rerun --failed`. Packages that are published already are skipped. The workflow
`Publish` can also be started by hand, with `dry_run` nothing is uploaded.
Never ask for the crates.io token, it is a secret of the GitHub repository.
