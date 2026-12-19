# Testing and releasing LibreTeX

This guide covers trying a build on Windows, building it yourself, and
publishing LibreTeX and its packs on GitHub as open source.

You don't need a build machine: GitHub Actions builds everything (see
`.github/workflows/ci.yml`). Every push and pull request produces a
Windows executable and the packs, and a version tag publishes them.

## 1. Try a build without compiling anything

1. Open the repository on GitHub, go to **Actions**, and open the latest
   **CI** run for your branch or pull request. Wait until it shows a green
   check. The Windows job can take over an hour the first time, while it
   compiles the native libraries, and much less once they're cached.
2. At the bottom of the run page, under **Artifacts**, download:
   - `LibreTeX-windows-x64`: the program, `LibreTeX.exe`.
   - `libretex-packs`: the downloadable packs and their `index.json`.
3. Unzip both, for example to `C:\LibreTeX-test\` and
   `C:\LibreTeX-test\packs\`.
4. Run `LibreTeX.exe`. The file isn't signed, so Windows SmartScreen may
   say "Windows protected your PC": click **More info → Run anyway**.

### Test checklist

- **New project:** File → New project…, pick an empty folder. The
  preview should show the PDF a few seconds later (the first compile
  builds the format and is slower).
- **Editing:** type `\sec`, check completion; make an error such as
  `\badcommand`, check the Problems panel and click the message to jump
  to the line.
- **Project tree:** add a subfolder with an image and `\includegraphics`
  it; rename and delete files from the tree.
- **Packs, offline:** in **Preferences**, set **Pack list address** to the
  `index.json` you unzipped, for example
  `C:\LibreTeX-test\packs\index.json`. Then:
  - Replace the document with slides:

    ```latex
    \documentclass{beamer}
    \usetheme{Madrid}
    \begin{document}
    \begin{frame}{Hello}
      It works.
    \end{frame}
    \end{document}
    ```

    The compile fails on `beamer.cls` and the Problems panel offers
    **Install**. Click it: the pack installs and the slides compile.
  - Open **Packages → Manage packages…** and install the **Student** kit.
  - Remove a pack and check that one another pack needs can't be removed.
- **Packs, online:** after the first release (section 4), clear the
  **Pack list address** field to go back to the GitHub address and
  install a pack from there.
- **Importer:** download a package from [CTAN](https://ctan.org) as a
  `.zip` (for example `tcolorbox`), import it with **Packages → Import
  package files or .zip…**, and `\usepackage` it.
- **Portable mode:** put an empty file named `libretex.portable` next to
  the exe. Settings, packs and the cache then go to a `libretex-data`
  folder beside it.

Installed packs live in `%LOCALAPPDATA%\LibreTeX\packs`; delete that
folder to start over.

## 2. Build it yourself on Windows (optional)

Only needed if you want to change the code.

1. Install [Git](https://git-scm.com/download/win),
   [Rust](https://rustup.rs) (choose the default MSVC toolchain; the
   installer offers the Visual Studio Build Tools), and
   [vcpkg](https://learn.microsoft.com/vcpkg/get_started/get-started):

   ```powershell
   git clone https://github.com/microsoft/vcpkg C:\vcpkg
   C:\vcpkg\bootstrap-vcpkg.bat
   C:\vcpkg\vcpkg install --triplet x64-windows-static-release fontconfig freetype "harfbuzz[graphite2]" icu
   ```

   The last command takes a while the first time.
2. Get the code:

   ```powershell
   git clone https://github.com/HalabiDaniel/libre-tex
   cd libre-tex
   ```

3. Put the built-in bundle where the build expects it. Either download the
   `libretex-bundle` artifact from a CI run and copy its
   `libretex-bundle.zip` into the `bundle\` folder, or build it (this
   downloads TeX Live files and takes a few minutes):

   ```powershell
   cargo run --release -p libretex-bundler -- all
   ```

4. Download `pdfium-win-x64.tgz` from
   [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases/latest),
   extract it, and build:

   ```powershell
   $env:VCPKG_ROOT = "C:\vcpkg"
   $env:TECTONIC_DEP_BACKEND = "vcpkg"
   $env:VCPKGRS_TRIPLET = "x64-windows-static-release"
   $env:RUSTFLAGS = "-Ctarget-feature=+crt-static"
   $env:LIBRETEX_EMBED_PDFIUM = "C:\path\to\pdfium\bin\pdfium.dll"
   cargo build --release -p libretex
   ```

   The program is `target\release\libretex.exe`. To make it about 20 MB
   smaller as CI does, also download `icu4c-<version>-data-bin-l.zip` for
   the ICU version vcpkg installed (it's in
   `C:\vcpkg\installed\x64-windows-static-release\include\unicode\uvernum.h`)
   from [ICU's releases](https://github.com/unicode-org/icu/releases), and
   set `$env:LIBRETEX_ICU_DATA` to the `icudt<NN>l.dat` inside before
   building.
5. Run the tests:

   ```powershell
   cargo test --release -p libretex-core -p libretex-tex
   ```

## 3. Publish the repository as open source

1. **Merge the work into `main`.** On the pull request, wait for CI to be
   green, then click **Merge pull request** (or **Squash and merge**).
2. **Check the license.** LibreTeX is offered under MIT or Apache-2.0
   (`LICENSE-MIT`, `LICENSE-APACHE`), the usual choice for Rust
   projects. To use another license, replace those files and the
   `license` field in `Cargo.toml`.
3. **Make the repository public.** **Settings → General → Danger Zone →
   Change repository visibility → Make public.** This is required for
   the app's pack downloads: GitHub only serves release files of public
   repositories without a login.
4. **Describe it.** On the repository's main page, click the gear next to
   **About** and add a description (for example "Offline LaTeX editor for
   Windows in a single executable"), the topics `latex`, `tex`,
   `editor`, `rust`, `windows`, `offline`, and tick **Releases**.
5. **Open it to contributors (optional).** In **Settings → General →
   Features**, keep **Issues** on and turn on **Discussions** if you want
   a place for questions.

## 4. Publish a release

A tag whose name starts with `v` makes CI build everything and publish:

- a release named after the tag, with `LibreTeX.exe` attached and notes
  generated from the merged pull requests;
- the packs, to a release named `packs`, created on first use. The app
  downloads from its fixed address,
  `https://github.com/HalabiDaniel/libre-tex/releases/download/packs/index.json`.

Steps:

1. Make sure the version in `Cargo.toml` (`[workspace.package] version`)
   is the one you're releasing, for example `0.1.0`. If you change it,
   commit and push that to `main` first.
2. Tag `main` and push the tag:

   ```bash
   git checkout main
   git pull
   git tag v0.1.0
   git push origin v0.1.0
   ```

   (Without Git on the command line: **Releases → Draft a new release →
   Choose a tag**, type `v0.1.0`, **Create new tag on publish**, target
   `main`, then **Publish release**. CI then attaches the files to that
   release.)
3. Watch the run in **Actions**. When it finishes, **Releases** shows
   `v0.1.0` with `LibreTeX.exe`, and `LibreTeX packs` with the pack zips
   and `index.json`.
4. Check it like a user would: download `LibreTeX.exe` from the release,
   run it, and install a pack from **Packages → Manage packages…** with
   the default pack list address.

For later releases, bump the version, then tag `v0.1.1`, `v0.2.0` and so
on. Every release uploads its packs again: unchanged packs keep their
file names and are skipped, changed ones are added under new names, and
`index.json` is replaced last. Users who already installed a pack see
**Update** when it changed.

## Code signing

Releases can be signed for free through
[SignPath Foundation](https://signpath.org/), which signs open source
projects with its own certificate (the publisher Windows shows is
"SignPath Foundation"). Until it is set up, the signing step in the
release job is skipped and releases are unsigned.

The project already meets SignPath's technical requirements: the exe is
built by GitHub Actions on GitHub-hosted runners, it carries version
information (product name "LibreTeX" and the version from `Cargo.toml`),
and the README has the required **Code signing policy**, privacy and
uninstall sections. Read their
[conditions](https://signpath.org/terms) before applying.

### 1. Apply

1. Make sure the repository is public and at least one release is
   published (SignPath only accepts projects that are already released).
2. Turn on two-factor authentication on GitHub (and later on SignPath).
3. Apply on [signpath.org](https://signpath.org/) and wait for approval.
   This is a manual review and can take a while.

### 2. Set up SignPath

Once approved, in [SignPath](https://app.signpath.io):

1. Add the predefined trusted build system **GitHub.com** to your
   organization and link it to the LibreTeX project.
2. Optionally install the [SignPath GitHub App](https://github.com/apps/signpath)
   on the repository.
3. In the project, open the artifact configuration and paste
   [`.signpath/artifact-configuration.xml`](../.signpath/artifact-configuration.xml).
   Make it the default.
4. Check the signing policy for releases (usually `release-signing`) and
   make yourself its approver.
5. Add a CI user with the **Submitter** role on that signing policy, and
   copy its API token.
6. Note the organization ID (organization settings) and the project's
   slug.

### 3. Connect GitHub

In the repository: **Settings → Secrets and variables → Actions**.

- **Secrets** tab: add `SIGNPATH_API_TOKEN` with the CI user's API token.
- **Variables** tab: add `SIGNPATH_ORGANIZATION_ID` with the organization
  ID. If the project slug isn't `libre-tex`, or the policy slug isn't
  `release-signing`, also add `SIGNPATH_PROJECT_SLUG` or
  `SIGNPATH_SIGNING_POLICY_SLUG`.

Setting `SIGNPATH_ORGANIZATION_ID` turns signing on.

### 4. Release

Tag a release as in section 4. The release job now stops at **Sign
LibreTeX.exe** and SignPath asks you to approve the request (by email and
on its website). Approve it within 2 hours: the job then downloads the
signed exe and publishes it. If you miss the window, or the request is
denied, nothing is published; use **Re-run failed jobs** on the run.

The version in the tag must match the version in `Cargo.toml`
(`v0.2.0` and `0.2.0`), or SignPath refuses to sign.

To check a download: right-click `LibreTeX.exe` → **Properties** →
**Digital Signatures**.

## Troubleshooting

- **The release job didn't run:** it only runs for tags starting with `v`,
  and only when the Linux and Windows jobs passed.
- **"Resource not accessible by integration" in the release job:** in
  **Settings → Actions → General → Workflow permissions**, choose
  **Read and write permissions**.
- **The app says it can't fetch the pack list:** the repository is still
  private, or no `v*` release has been published yet.
- **SmartScreen warnings for every user:** the exe isn't code-signed yet
  (see [Code signing](#code-signing)). Even signed, a new release can show
  a warning until enough people have downloaded it.
- **Signing fails with a metadata error:** the tag and the version in
  `Cargo.toml` differ.
