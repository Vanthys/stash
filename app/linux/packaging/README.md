# Packaging for Linux

What a distro package installs next to the bundle, wherever that goes:

- `com.vanthys.stash.desktop` in `/usr/share/applications`. The app writes its own entry only when there is none.
- `runner/resources/app_icon.png` as `/usr/share/icons/hicolor/512x512/apps/com.vanthys.stash.png`. No other sizes: the app puts the icon in the accent color into the user's theme at 512px, and another size would win over it.
- An empty `data/packaged` in the bundle, which turns off the app's own update check.

`arch/build.sh` makes the pacman package from the official Linux build. CI runs it, and for stable releases also signs the package and uploads it to the `pacman` release, which pacman reads as a repository.
