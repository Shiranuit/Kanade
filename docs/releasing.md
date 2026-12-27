# Making a release

GitHub builds Kanade for Windows, Linux and macOS, starts each once to see that it works, and attaches the files to the release. The recipe is [`release.yml`](../.github/workflows/release.yml).

1. Set the new version under `[workspace.package]` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows, and commit both.
2. Tag it and push the tag:

   ```
   git tag v0.2.0
   git push origin v0.2.0
   ```

   Or make the release on GitHub's page with a new tag. Both work.

3. After a while the release holds a file for each system, and `SHA256SUMS.txt`.

If the tag and `Cargo.toml` disagree, the build stops at once and says so. A tag with something behind the version, such as `v0.2.0-test1`, makes a pre-release.

Before anything is attached, [`try.py`](../.github/try.py) starts what was packed on each system: an assistant writes a small song and exports it, then the window opens and is pictured. The pictures are kept with the run for a week.

**To try the build without a release**, start *Release* by hand on the *Actions* page and choose a system. The files are then attached to that run.

The files are not signed. That needs a paid certificate from Microsoft and Apple each. Until then, the systems warn at the first start, as [Install](install.md) explains.
