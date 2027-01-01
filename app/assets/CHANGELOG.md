# Changelog

## [0.4.2](https://github.com/Vanthys/stash/compare/app-v0.4.1...app-v0.4.2) (2026-12-31)


### Fixes

* build the Android app with Java 21 ([#270](https://github.com/Vanthys/stash/issues/270)) ([608e1a6](https://github.com/Vanthys/stash/commit/608e1a679d310f375f3f2a4bb5d5b5c3f63abb0c))

## [0.4.1](https://github.com/Vanthys/stash/compare/app-v0.4.0...app-v0.4.1) (2026-12-31)


### Features

* fullscreen and a tidier sheet for new items on mobile ([#267](https://github.com/Vanthys/stash/issues/267)) ([390a5c4](https://github.com/Vanthys/stash/commit/390a5c466ace50ed20783dd629455761f1effc56))


### Fixes

* keep the app open on Android after an icon change ([#264](https://github.com/Vanthys/stash/issues/264)) ([6feca57](https://github.com/Vanthys/stash/commit/6feca57767468cede38ecc5c30c098d0d7e38a4f))
* ship the Visual C++ runtime with the Windows build ([#265](https://github.com/Vanthys/stash/issues/265)) ([a630d89](https://github.com/Vanthys/stash/commit/a630d89448d8f0d690fcfc5da360b53da1696d64))

## [0.4.0](https://github.com/Vanthys/stash/compare/app-v0.3.1...app-v0.4.0) (2026-12-31)


### Features

* bundle IBM Plex Sans and JuliaMono so text looks the same everywhere ([#242](https://github.com/Vanthys/stash/issues/242)) ([37dda4c](https://github.com/Vanthys/stash/commit/37dda4cbf4c814fc23596cce88b6921c90981a1f))
* desktop layout for wide windows ([#249](https://github.com/Vanthys/stash/issues/249)) ([56bc6f2](https://github.com/Vanthys/stash/commit/56bc6f2df204ed881810ee972931b37ff66aa982))
* download page and install script for Linux ([#260](https://github.com/Vanthys/stash/issues/260)) ([7697b41](https://github.com/Vanthys/stash/commit/7697b41046e3975c258614443fbbfb861c8583e0))
* install updates on Linux ([#259](https://github.com/Vanthys/stash/issues/259)) ([2c420a6](https://github.com/Vanthys/stash/commit/2c420a642589bab0ded00a347dc3a1405a190864))
* leave the menu entry and updates to a Linux package ([#256](https://github.com/Vanthys/stash/issues/256)) ([4fca2bd](https://github.com/Vanthys/stash/commit/4fca2bd40164ee80ffea6b742a637311cefc3534))
* move items between groups right away, with undo ([#251](https://github.com/Vanthys/stash/issues/251)) ([20a8181](https://github.com/Vanthys/stash/commit/20a8181e3b94c6ea367171e4cf6935f334b40b10))
* pacman repository for Arch ([#257](https://github.com/Vanthys/stash/issues/257)) ([8b8cff7](https://github.com/Vanthys/stash/commit/8b8cff72f7c7ce3d6f622f4c41215a2367a8b4d8))
* render note math with IBM Plex Math ([#244](https://github.com/Vanthys/stash/issues/244)) ([6d47723](https://github.com/Vanthys/stash/commit/6d4772316dab6d44dec762892e18b069f14510fd))
* settings over the cards, in fewer sections ([#250](https://github.com/Vanthys/stash/issues/250)) ([d36eecb](https://github.com/Vanthys/stash/commit/d36eecb9b738b0fca7f6d82d65791e5bbe46601f))
* show mixed groups in their own section ([#245](https://github.com/Vanthys/stash/issues/245)) ([6216687](https://github.com/Vanthys/stash/commit/6216687e48b4123fe3cdf8daee4a420081198826))
* show text attachments in the viewer ([#236](https://github.com/Vanthys/stash/issues/236)) ([9b97d56](https://github.com/Vanthys/stash/commit/9b97d5659bc0bc4bdd3c0b4bfaa8d474d6dce804))
* turn pasted lists and cells into markdown ([#246](https://github.com/Vanthys/stash/issues/246)) ([a3df6e5](https://github.com/Vanthys/stash/commit/a3df6e5c8db32e78adc7af089c3f9e19f350595f))


### Fixes

* don't look up NearbyModel in JoinPanel's dispose ([#243](https://github.com/Vanthys/stash/issues/243)) ([b9914b2](https://github.com/Vanthys/stash/commit/b9914b26375190fd446e8ffe440866d95955d469))
* keep an attachment's original name when opening or sharing it ([#234](https://github.com/Vanthys/stash/issues/234)) ([69eb5a1](https://github.com/Vanthys/stash/commit/69eb5a162c19515d48ad1ae26aea6bdc20bd5c06))
* start on Linux distros with another FFmpeg version ([#255](https://github.com/Vanthys/stash/issues/255)) ([cc0f5a8](https://github.com/Vanthys/stash/commit/cc0f5a8ed8e4203b4ad5d01f7f26d5a90e46aced))

## [0.3.1](https://github.com/Vanthys/stash/compare/app-v0.3.0...app-v0.3.1) (2026-12-11)


### Features

* receive Android shares without receive_sharing_intent ([#228](https://github.com/Vanthys/stash/issues/228)) ([b331ab6](https://github.com/Vanthys/stash/commit/b331ab66397be3fcd5f840bcf65630376df9bf15))
* render markdown notes without a dependency so a selection runs across blocks ([#223](https://github.com/Vanthys/stash/issues/223)) ([1b8d652](https://github.com/Vanthys/stash/commit/1b8d65204e8f674ec5f83320ae54370204b6ddbd))
* say when the relay rejects the passphrase ([#215](https://github.com/Vanthys/stash/issues/215)) ([adab59c](https://github.com/Vanthys/stash/commit/adab59c63275e937daf52351988040d14dbfaf89))
* style the note source while editing ([#227](https://github.com/Vanthys/stash/issues/227)) ([374fb67](https://github.com/Vanthys/stash/commit/374fb678b2139c51ddd18849248c922559be9b5e))
* swipe through an item's attachments in the viewer ([#231](https://github.com/Vanthys/stash/issues/231)) ([56e610b](https://github.com/Vanthys/stash/commit/56e610b1d8fc26f3af2a6191fa1234cb835a6422))
* write note math in Typst ([#225](https://github.com/Vanthys/stash/issues/225)) ([d7fc1a2](https://github.com/Vanthys/stash/commit/d7fc1a2d21dfbd9b945b8c293466682e25b33f3d))


### Fixes

* ask for the macOS keychain password once after an update ([#230](https://github.com/Vanthys/stash/issues/230)) ([4f4ca42](https://github.com/Vanthys/stash/commit/4f4ca42d0866807567e6aaa92fb36136aef2749a))
* keep the Add button in view when compose has many attachments ([#209](https://github.com/Vanthys/stash/issues/209)) ([a859693](https://github.com/Vanthys/stash/commit/a85969330c2a93112dcba99a636916e15a8c9276))
* lay out math with roots and stretched brackets in table cells ([#229](https://github.com/Vanthys/stash/issues/229)) ([d1e238d](https://github.com/Vanthys/stash/commit/d1e238da9c7a46b3aed19ca046441084f62f5c9a))
* stop rebuilding every card on screen while the home grid scrolls ([#232](https://github.com/Vanthys/stash/issues/232)) ([4d9c9ed](https://github.com/Vanthys/stash/commit/4d9c9ed46ebe978dfddaccb0bcf79f98cc6e9b9d))
* strip carriage returns when pruning dev builds on Windows ([#213](https://github.com/Vanthys/stash/issues/213)) ([2dd5f33](https://github.com/Vanthys/stash/commit/2dd5f3325facf1d6be9ff1175486cb1ba2379847))

## [0.3.0](https://github.com/Vanthys/stash/compare/app-v0.2.0...app-v0.3.0) (2026-12-07)


### ⚠ BREAKING CHANGES

* retime edits from a far-future clock so later edits still win ([#179](https://github.com/Vanthys/stash/issues/179))
* change control tokens every week instead of never ([#178](https://github.com/Vanthys/stash/issues/178))
* key the LAN ack to the pair so it doesn't identify the device that sent it ([#177](https://github.com/Vanthys/stash/issues/177))
* encrypt attachments in chunks and stream them end to end ([#173](https://github.com/Vanthys/stash/issues/173))
* compare a code before admitting a device paired by code ([#169](https://github.com/Vanthys/stash/issues/169))
* hide device ids from the relay and the LAN ([#164](https://github.com/Vanthys/stash/issues/164))
* reconcile state between devices over the relay
* carry removals in rotations, settle concurrent rotations and bind joins to their key ([#160](https://github.com/Vanthys/stash/issues/160))

### Features

* add a tray icon that can keep Stash running with its window closed ([#148](https://github.com/Vanthys/stash/issues/148)) ([3705702](https://github.com/Vanthys/stash/commit/370570217dc40bd919e0663695b88bb53e1c67e6))
* add support for audio files ([#149](https://github.com/Vanthys/stash/issues/149)) ([1cebd12](https://github.com/Vanthys/stash/commit/1cebd12d884e63749fe382414ca575e07e3c5a8b))
* carry removals in rotations, settle concurrent rotations and bind joins to their key ([#160](https://github.com/Vanthys/stash/issues/160)) ([323dbfd](https://github.com/Vanthys/stash/commit/323dbfd596a3c266b507510795b4a968cd3a97e5))
* change control tokens every week instead of never ([#178](https://github.com/Vanthys/stash/issues/178)) ([e2166a7](https://github.com/Vanthys/stash/commit/e2166a7433177a3f7df6cc0766bf060186bf8484))
* check for signed updates on a stable or dev channel ([#186](https://github.com/Vanthys/stash/issues/186)) ([dce692e](https://github.com/Vanthys/stash/commit/dce692ed79c01cab822298664bccd1dcda470218))
* compare a code before admitting a device paired by code ([#169](https://github.com/Vanthys/stash/issues/169)) ([ef6a80f](https://github.com/Vanthys/stash/commit/ef6a80f1f19a04bd97ab297a0ef34a32bd336726))
* encrypt attachments in chunks and stream them end to end ([#173](https://github.com/Vanthys/stash/issues/173)) ([c82faea](https://github.com/Vanthys/stash/commit/c82faeabf1755dc9f1714114ef2c6fc3b11fb440))
* hide device ids from the relay and the LAN ([#164](https://github.com/Vanthys/stash/issues/164)) ([547acdc](https://github.com/Vanthys/stash/commit/547acdc3791cb8b977718b5f2a24e6152e677389))
* key the LAN ack to the pair so it doesn't identify the device that sent it ([#177](https://github.com/Vanthys/stash/issues/177)) ([849431f](https://github.com/Vanthys/stash/commit/849431fb639ac59c318ec5f4edd531124fc7e2c3))
* make relay retention, persistence and size limits configurable and report them in /health ([fce6ca1](https://github.com/Vanthys/stash/commit/fce6ca17bd036d6e3b41330e6d797fcacca01976))
* publish macOS builds that update themselves ([#190](https://github.com/Vanthys/stash/issues/190)) ([f5f4357](https://github.com/Vanthys/stash/commit/f5f435789f81b341e862e50ed9bb78cf3e149097))
* reconcile state between devices over the relay ([60b4cc5](https://github.com/Vanthys/stash/commit/60b4cc5bc64e1a2fc2f89631fb881b10e2d0f3af))
* retime edits from a far-future clock so later edits still win ([#179](https://github.com/Vanthys/stash/issues/179)) ([e6d6895](https://github.com/Vanthys/stash/commit/e6d68958ddaacf20f22820ea9af97bb15a7d5399))
* show Rust crate licenses on the license page ([#150](https://github.com/Vanthys/stash/issues/150)) ([f00eb3b](https://github.com/Vanthys/stash/commit/f00eb3b51901ccb7619ea585fa27d0fa08ca2746))
* show the relay's retention and limits on the relay page ([62ed9a2](https://github.com/Vanthys/stash/commit/62ed9a25b558bbb8a85a74b4d56426693399aa21))
* show what's new after an update and on the About page ([#185](https://github.com/Vanthys/stash/issues/185)) ([d24d23f](https://github.com/Vanthys/stash/commit/d24d23f1c04530bcff0b57f616ee8796d1b53afa))
* upload large attachments to the relay only when a device asks for them ([5bed5f6](https://github.com/Vanthys/stash/commit/5bed5f6bebe2cfa57fa641dd4cfb446a871274a9))


### Fixes

* bound how far a remote timestamp can move the hybrid logical clock ([#162](https://github.com/Vanthys/stash/issues/162)) ([f278ad0](https://github.com/Vanthys/stash/commit/f278ad0358df05e0c60dd6e44c9cb3838325da46))
* copy the tray crate into the relay image so cargo can load the workspace ([e57d256](https://github.com/Vanthys/stash/commit/e57d2566782a3fd1922e5db5eb7781045068ea46))
* count an item as synced once a member that doesn't poll shows it has it ([#170](https://github.com/Vanthys/stash/issues/170)) ([ba2d87b](https://github.com/Vanthys/stash/commit/ba2d87bac18b0a35ed22ceeecb69e0919f0e9ce5))
* hide relay errors while the phone is locked and just after unlocking ([#142](https://github.com/Vanthys/stash/issues/142)) ([886a268](https://github.com/Vanthys/stash/commit/886a2681c45dfa0a7358d80478d3e1013fd978ce))
* keep a joiner's pairing secrets across restarts ([#176](https://github.com/Vanthys/stash/issues/176)) ([08fbd4a](https://github.com/Vanthys/stash/commit/08fbd4a6c70e673ddc88b3b91780b418468d320a))
* open LAN frames as they arrive and cap what one connection may send ([#163](https://github.com/Vanthys/stash/issues/163)) ([c7e3883](https://github.com/Vanthys/stash/commit/c7e3883947166d8a5b006a367a958c4bd3dd6838))
* replace mobile_scanner with flutter_zxing for QR scanning ([#145](https://github.com/Vanthys/stash/issues/145)) ([7a880d3](https://github.com/Vanthys/stash/commit/7a880d3a2562cd1bb82bde9f219b2144f222b2b4))
* start Stash the way Explorer does and bring the new launcher to existing installs ([#192](https://github.com/Vanthys/stash/issues/192)) ([e85f975](https://github.com/Vanthys/stash/commit/e85f975317527704b323f81cc3e44de0712c1967))
* stop two syncs of one item at once from freezing the session ([#174](https://github.com/Vanthys/stash/issues/174)) ([0b6c59f](https://github.com/Vanthys/stash/commit/0b6c59fe32f594d73562da006a8b3b26a7ad3a52))
* stretch a lone attachment across its card ([#195](https://github.com/Vanthys/stash/issues/195)) ([7599880](https://github.com/Vanthys/stash/commit/75998807cca4ee659c9722a6fe55721b8175b40a))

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
