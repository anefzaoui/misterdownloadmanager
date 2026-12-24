# Texts held back until the package sources are live

Not true yet: nothing here goes on a page before the steps in [README.md](README.md#going-live) are
done. Replace `<fingerprint>` with the key's.

## docs/linux-ubuntu-debian.md

Replaces the **Install** section's steps; the `.deb` from the Releases page stays as the second way.

> ## Install
>
> 1. Add MDM's package source:
>
>    ```sh
>    sudo wget -O /etc/apt/sources.list.d/misterdownloadmanager.sources https://misterdownloadmanager.com/linux/misterdownloadmanager.sources
>    ```
>
> 2. Install MDM:
>
>    ```sh
>    sudo apt update
>    sudo apt install misterdownloadmanager
>    ```
>
> 3. Start **Mister Download Manager** from your applications menu.
>
> That one file has the source's address and the key that signs it (fingerprint `<fingerprint>`). APT
> refuses anything the key didn't sign.

Replaces **Update**:

> MDM updates with the rest of your system: `sudo apt update` and `sudo apt upgrade`, or your
> desktop's software updater. **Help → Check for updates** still says when a newer version is out.

Added to **Uninstall**:

> To remove the package source too: `sudo rm /etc/apt/sources.list.d/misterdownloadmanager.sources`.

## docs/linux-fedora-opensuse.md

Replaces **Install on Fedora**'s steps; the `.rpm` from the Releases page stays as the second way.

> 1. Add MDM's package source:
>
>    ```sh
>    sudo curl -fLo /etc/yum.repos.d/misterdownloadmanager.repo https://misterdownloadmanager.com/linux/misterdownloadmanager.repo
>    ```
>
> 2. Install MDM: `sudo dnf install misterdownloadmanager`. The first time, dnf shows the key that
>    signs the packages: its fingerprint is `<fingerprint>`.

Replaces **On openSUSE** (only after a release newer than 0.6.1: older ones can't be installed by zypper):

> Add the source with
> `sudo zypper addrepo https://misterdownloadmanager.com/linux/misterdownloadmanager.repo`, then
> `sudo zypper install misterdownloadmanager`. zypper asks whether to trust the key: compare its
> fingerprint with the one above. Updates come with `sudo zypper update` (Tumbleweed: `sudo zypper dup`).

Replaces **Update**:

> MDM updates with the rest of your system: `sudo dnf upgrade`, or your desktop's software updater.

Added to **Uninstall**:

> To remove the package source too: `sudo rm /etc/yum.repos.d/misterdownloadmanager.repo`.

## docs/linux-arch.md

A new section, after the two files:

> ## Build the package yourself
>
> `...-arch-pkgbuild.tar.gz` on the Releases page has a `PKGBUILD` that installs the release's own
> files, with the menu entry and the browsers' helper files. Unpack it, and in its folder run
> `makepkg -si`. For a new version, do the same with the new release's file.

## docs/linux.md

Replaces "MDM is not in your distribution's own repositories, and it has no package repository of its
own yet...":

> MDM is not in your distribution's own repositories. It has its own: add it once, and MDM installs
> and updates with the rest of your system on
> [Ubuntu, Mint and Debian](linux-ubuntu-debian.md) and [Fedora](linux-fedora-opensuse.md).

## README.md and the download page

> Ubuntu, Debian, Mint and Fedora: add MDM's package source once, and it updates with your system
> ([how](docs/linux.md)).

## changes/

> ### Added
>
> - **Package sources for Linux** ([#2174](https://github.com/anefzaoui/misterdownloadmanager/issues/2174)):
>   on Ubuntu, Debian, Mint and Fedora, MDM installs with `apt` or `dnf` and updates with the rest of
>   the system. Each release also has a PKGBUILD for Arch.
