# Linux package sources

So that MDM installs and updates with the system's own tools: an APT source (Debian, Ubuntu, Mint),
an RPM source (Fedora, RHEL 10) and an Arch package. **Prepared, not live**: they start with the
first release made after the steps under [Going live](#going-live). Until then no release has them,
the website has no `/linux/`, and no guide mentions them.

| File | What |
|---|---|
| [`sources.py`](sources.py) | Signs and indexes a release's `.deb` and `.rpm` files, and writes the PKGBUILD |
| [`arch/PKGBUILD.in`](arch/PKGBUILD.in) | The Arch package's template: the release's `.deb`, unpacked |
| [`try.py`](try.py), [`lab.py`](lab.py) | Install and update in clean containers of seven systems, with a throwaway key |
| [`WHEN-LIVE.md`](WHEN-LIVE.md) | The guides', README's, website's and changelog's texts, held back until then |
| [`../../website/linuxsources.py`](../../website/linuxsources.py) | The website's `/linux/`, from the latest release |

## How it works

`sources.py build` runs on a release's files before anything takes their checksums. It needs the
secret `MDM_LINUX_SOURCES_KEY`; without it, it prints one line and changes nothing. It adds to the
release:

- **`InRelease` and `Packages`**, the APT source. Its address is
  `github.com/anefzaoui/misterdownloadmanager/releases/latest/download/`, so APT always reads the
  latest release's own files. A package's address has its version, so an install begun before a new
  release still finds its file.
- **`...-linux-sources.tar.gz`**, which the website's build unpacks to
  `misterdownloadmanager.com/linux/`: the RPM source's index (dnf wants it in a folder of its own,
  which a release can't have), the public key, and `misterdownloadmanager.sources` and `.repo`, the
  one file a person adds. The packages themselves come from GitHub, never from the website.
- **`...-arch-pkgbuild.tar.gz`**, the PKGBUILD and `.SRCINFO` with this release's checksums.

It also signs each `.rpm` inside the file: dnf checks that signature and the index's. APT checks the
index, which has each `.deb`'s SHA-256.

openSUSE isn't served yet: zypper looks for the packages beside the index instead of at the address
the index gives, and the `.rpm` asks for its libraries by Fedora's names.

A release that lacks one processor's packages still gets its sources, with a warning. A key that
can't be read, a package that isn't the release's version or a signature that doesn't verify stops
the release before anything is published.

## Going live

1. **The key.** On a computer that is not a build machine, in a new `GNUPGHOME`:
   `gpg --quick-generate-key "Mister Download Manager Linux packages" rsa4096 sign never` with an
   empty passphrase (the release job can't type one). Keep an offline copy of
   `gpg --armor --export-secret-keys`: if the key is lost, everyone has to add the source again.
   A key of its own, not the release key: one step uses it, and it can be replaced alone.
2. **The secret.** The armored private key as the repository secret `MDM_LINUX_SOURCES_KEY`.
3. **A release**, made as always. Its log's "Linux package sources" step ends with the key's
   fingerprint: compare it with the key's.
4. **Try it** on a real Debian or Ubuntu and a real Fedora with the commands in
   [WHEN-LIVE.md](WHEN-LIVE.md), after the website's build that follows the release.
5. **The texts**: a pull request that moves WHEN-LIVE.md's texts to their pages, with the key's
   fingerprint.

From then on every release needs the key: APT and dnf report an error on a source whose latest
release has none.

**The AUR.** The name `misterdownloadmanager-bin` is taken there: a volunteer keeps that package,
made from MDM's releases. The AUR has no second package of one name, so either that maintainer takes
this PKGBUILD or adds MDM's author as co-maintainer, or it isn't sent there. Nothing here sends it.
Without the AUR it installs with `makepkg -si` from the release's archive.

## Trying it

```sh
python3 -I tools/release/linux/try.py               # every system; or: try.py debian:13 fedora:latest
python3 -I -m unittest discover -s tools/release/tests -p "test_linux*" -v
```

CI runs the second on every pull request, and the first inside it for one that changes the sources.
