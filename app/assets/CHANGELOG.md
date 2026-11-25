# Changelog

## [0.2.0](https://github.com/Vanthys/stash/compare/app-v0.1.0...app-v0.2.0) (2026-10-31)


### Features

* app icon follows the accent and system colors on every platform ([#112](https://github.com/Vanthys/stash/issues/112)) ([01bb06f](https://github.com/Vanthys/stash/commit/01bb06f264c82de50dc604fb7847b5e0a327794b))
* draw our own window title bar on Windows and Linux ([6c74cf5](https://github.com/Vanthys/stash/commit/6c74cf5c9d6d486fc92bc225842e1fd55396c072))
* guided onboarding with sync choices, and find nearby members once joined ([#130](https://github.com/Vanthys/stash/issues/130)) ([ce30a22](https://github.com/Vanthys/stash/commit/ce30a223bf9561beb3c9b55a1c10a80dc1ebaf08))
* pair nearby devices over the local network ([#128](https://github.com/Vanthys/stash/issues/128)) ([83ee6a2](https://github.com/Vanthys/stash/commit/83ee6a280cf59c85511a819ee2fca7a8177b7e47))
* show the app logo in onboarding and on the about page ([#133](https://github.com/Vanthys/stash/issues/133)) ([9709646](https://github.com/Vanthys/stash/commit/97096469c0d83c0068ca943f5d67124d06d65328))
* support macos ([6df3eab](https://github.com/Vanthys/stash/commit/6df3eabad0563b89e8c59cec3cd318fbb529cc22))
* support macos ([22182b2](https://github.com/Vanthys/stash/commit/22182b2ba6846ff1ef2c72ea798d72745f454b36))
* sync directly with devices on the same network, without a relay ([#124](https://github.com/Vanthys/stash/issues/124)) ([584cb01](https://github.com/Vanthys/stash/commit/584cb01a06306353a40ecd25f7895166741d0ea7))
* track which transports each device uses, and hold changes for devices that don't poll the relay ([#132](https://github.com/Vanthys/stash/issues/132)) ([0ed9bbe](https://github.com/Vanthys/stash/commit/0ed9bbe83ec0847cabf6dc3846137428d77fefe3))
* use the app bar as the window title bar ([04baec9](https://github.com/Vanthys/stash/commit/04baec90f139be66d4e4232de594c240acafad93))


### Fixes

* attachment size moves next to filename instead of below it ([d452e26](https://github.com/Vanthys/stash/commit/d452e2637d444d9a6b2369aca6065d349a2cdf71))
* correctness bugs found in code review ([026e4cd](https://github.com/Vanthys/stash/commit/026e4cd1e6f13885a42764b6d5f389300ea6dbac))
* flutter lifecycle and stale-state bugs ([1e2bca8](https://github.com/Vanthys/stash/commit/1e2bca850d9624185f4f2d3752463b89bc7f347b))
* hold back edits until uploads finish and resend failed membership messages ([63b2f69](https://github.com/Vanthys/stash/commit/63b2f6959b671b5d482c7769b2f98db59767bcbc))
* hold group broadcasts for pending uploads, retry sync on edit, and flush pending items in sync_now ([3b008a2](https://github.com/Vanthys/stash/commit/3b008a2c3b187d379005056c823eff2fa6c0d855))
* include and attach the window chrome in the Linux runner ([97e4952](https://github.com/Vanthys/stash/commit/97e4952d671e80947278689a6ab55b1871621bce))
* key temp files by name and strip trailing dots from file names ([0f1fd1b](https://github.com/Vanthys/stash/commit/0f1fd1b33c615a437d9486b2fb327f0dedfb3234))
* leaving a stash tells the other devices, and a remaining member rotates the epoch ([#121](https://github.com/Vanthys/stash/issues/121)) ([2d4c477](https://github.com/Vanthys/stash/commit/2d4c4776f02c28e19d82bfef408534692283ef3c))
* pairing polls back off and time out, skip bad responses, and can show the code again ([600bac4](https://github.com/Vanthys/stash/commit/600bac41bc8a99b6cd74a4bb580a3b90e52ac431))
* play videos on Linux and Windows through media_kit ([#139](https://github.com/Vanthys/stash/issues/139)) ([3128765](https://github.com/Vanthys/stash/commit/3128765a62b21b9d83bf35fe4f79769e762b4088))
* release the engine lock before network calls in the session ([fa223f5](https://github.com/Vanthys/stash/commit/fa223f594fc45bce5d298a2926e32a21d230564b))
* report peers' membership changes and never drop session events ([bd640fa](https://github.com/Vanthys/stash/commit/bd640fae2ef532527838f72ca0c2602707d0a97f))
* retry deleting stash files on reset while Windows still holds them open ([#134](https://github.com/Vanthys/stash/issues/134)) ([583eed8](https://github.com/Vanthys/stash/commit/583eed8815168517d6bedf87ab390b7597a453f9))
* retry thumbnails that failed to fetch after a sync or when nearby devices change ([#135](https://github.com/Vanthys/stash/issues/135)) ([2c00dab](https://github.com/Vanthys/stash/commit/2c00dab519dd7a85b1851e39e421a25fd764847d))
* show local note changes right away and sanitize temp file names ([4770e6b](https://github.com/Vanthys/stash/commit/4770e6bb0660f65cc13211f95083988bc48997b0))
* show SVG attachments in previews, thumbnails and the viewer ([#136](https://github.com/Vanthys/stash/issues/136)) ([bb5e478](https://github.com/Vanthys/stash/commit/bb5e47849729e25e05b2f3bbe35a80e2dc5b227c))
* size the app bar by the theme toolbar height and draw the title bar on macOS ([#113](https://github.com/Vanthys/stash/issues/113)) ([a6029c3](https://github.com/Vanthys/stash/commit/a6029c3ebf5be9d9f038f8de66ef1286d254c57b))


### Performance

* speed up builds with target ABI detection, task caching, and parallel gradle on android ([592330c](https://github.com/Vanthys/stash/commit/592330c73457b339e93e30db8a22767248ea9689))
* speed up builds with target ABI detection, task caching, and parallel gradle on android ([a3674ec](https://github.com/Vanthys/stash/commit/a3674ec28d8800edc4ef46c6b8e3e8739e4cbdae))
