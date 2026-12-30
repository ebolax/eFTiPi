# eFTiPi

Target only macOS on Apple Silicon (`aarch64-apple-darwin`).

Use eFTiPi for the product, eftipi for the executable and EFTIPI_ for
environment variables. See README.md for build and test commands. Follow
the local AGENTS.md when present and record changes there.

Keep CHANGELOG.md at zero bytes until the stable 1.0.0 release. Do not add
a heading, placeholder, release notes or a trailing newline before then.

Keep the RustZilla attribution in README.md and NOTICE. Include LICENSE
and NOTICE in all packages and archives.

Use scripts/set-version.sh --check to verify both workspace packages.
scripts/release.sh --dry-run X.Y.Z builds an Apple Silicon app, DMG and ZIP without changing
the workspace version or publishing. RC_REPACK=1 requires the current
version. With --dry-run it only rebuilds locally. Without --dry-run,
release.sh can push main and publish or replace GitHub release assets.
