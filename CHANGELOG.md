# Changelog

## [Unreleased]

### Added

- **Desktop + In-game** — Run History shows difficulty and modifier badges beside each run when recorded. Hover over the badges or browse with the D-pad to see modifier effects.
- **Desktop** — A portable Windows x64 ZIP lets you browse runs and saves without installing Buddy. Move the folder to take your library, preferences and favorites with you.
- **Desktop + In-game** — At Sandman, Buddy compares confirmed unsold items against your Dream Shards. It shows the estimated price and remaining balance, or how much more to save. Run History shows the available stock and advice for supported recordings.
- **In-game** — Weigh Chapter of Dreams against your purchasing power and Aladdin’s Dream Wish cost. Golden Egg estimates use observed Sandman spending in the current chapter.
- **Installer** — Windows x64 Setup offers the desktop viewer, in-game overlay with automatic recording, or both. Choose the active RSMM profile and start **Ravenswatch with Buddy** from the Start menu.
- **Desktop** — **All Devices** (`all://`) combines local runs and cached SSH recordings, skipping duplicate copies. Search by device, hero or date. Open each server to refresh its recordings. Favorites in this view stay separate.
- **In-game** — Record damage taken, incoming hit counts, confirmed enemy kills by ability and the game's best hit. Discarded hits stay separate when the SDK reports them.
- **CLI** — `damage` shows these combat counters when available and includes the final hit from new recordings.
- **Desktop + In-game** — New recordings can link consecutive chapters across devices when the save fingerprints and run details match. This works with automatic backups off. Restoring a backup in Buddy starts a separate run.
- **CLI** — `history` identifies Magic Mirror purchases in existing recordings when the item grant, registration and shard balance agree.
- **Desktop** — Use the D-pad or left stick in Settings to switch libraries and select saved servers.
- **CLI** — `choices` shows when talent or item offers change in the same menu, including the Stars of Fate balance before and after. Experimental reroll costs appear separately.
- **Desktop** — Item tooltips now show combined effects for stacked Raven objects, Dreamcatcher, Dragon Hide, Goldilocks' Porridge, Green Armor, Moonstone and Ogre Blood.
- **In-game** — With advanced telemetry enabled, Buddy can record Sandman’s six item slots and sold flags. The `choices` command shows these experimental readings separately from shop pools.
- **In-game** — Record chapter reports, hero forms, down and feather-loss signals. Compatible loaders can also report hero-targeted modifiers and resource gains.
- **CLI** — `project` explains talent comparisons from a snapshot. `inspect --diagnostics` reports which optional SDK observers are available.
- **In-game** — Record links between reveal and interaction events, and track teleporter activations separately. Compatible SDKs can also report map and minimap marker changes. Unexplored locations stay off the overlay.
- **CLI** — `regression` checks recorded offers, rerolls, inventory and damage offline. Use `--summary` to count duplicate recordings once or `--strict` to treat warnings as failures.
- **CLI** — `regression --summary` counts recordings with specific telemetry, including observed Star changes, six shop slots, shield amounts and marker transitions.

### Changed

- **Desktop** — Buddy opens a little taller on larger displays to give the footer more padding.
- **Installer** — On a fresh interactive Windows installation, Setup preselects Desktop Buddy and the overlay when it detects the RSMM CLI. Otherwise it selects Desktop Buddy alone.
- **Installer** — Releases include a single `SHA256SUMS` file covering all four downloads.
- **In-game** — Talent recommendations across all 13 heroes now weigh rarity and recent enemy damage. When enough data is available, the overlay estimates how much a talent could increase total damage and explains when its effect applies.
- **In-game** — When comparing Ace of Spades, King of Clubs and Jack of Diamonds, Buddy accounts for copies already held and how much damage each ability deals.
- **Desktop** — A more compact handheld layout leaves room for damage, talents, magical objects and the Chronicle together.

### Fixed

- **Desktop + In-game** — Keep the confirmed solo hero when the game loses track of the player mid-chapter. Run History retains the last verified build and applies confirmed picks. Missing balances stay blank and matching Save & Quit checkpoints can still link to the run.
- **Installer** — Windows can remove the application and shortcuts if the original game, RSMM profile or CLI is missing. Buddy asks before leaving the mod in place.
- **Desktop** — The Windows viewer loads game icons from the folder selected during overlay setup.
- **In-game** — Windows records observed offer replacements and Star changes without requiring the experimental reroll cost probe.

- **Desktop + In-game** — Show level 10 Ultimate upgrades in offer order when the game mixes named and numbered IDs. Pied Piper no longer shows regular Virtuoso targets during upgrade selection.
- **Desktop + In-game** — Read party size and shard price modifiers from the scene. Solo locked chests can qualify for double rewards again, and the Chronicle distinguishes a party member going down from a solo down. Record shield amounts alongside the original status.
- **Desktop + In-game** — Recognize known Transfiguration forms from hero templates while waiting for the talent list. Existing inventory checks still apply.
- **Desktop + In-game** — Sun Wukong's verified inventory now carries through recognized Transfiguration forms without logging the same items as new pickups.
- **In-game** — Keep inventory tracking active through incomplete opening samples and clear stale item identities when the pool reloads. New recordings separate grant calls, distinct objects, copies and registrations.
- **CLI** — `inventory` reports saved object types and quantities separately. It only lists registered power-ups when the object IDs agree with the save.
- **Desktop** — Restored missing talent descriptions for Pied Piper and Kintarō.
- **In-game** — Match interaction outcomes to a recent target even when the game sends local success to the hero. Discard conflicting or expired requests.
- **Desktop** — Prevented chapter labels from overlapping or extending past the timeline.
- **Desktop** — Corrected oversized text and missing build details in Steam Deck Game Mode when X11 applies display scaling.

## [0.1.0] - 2026-12-18

### Added

- **In-game** — SteamOS overlay with hero stats, damage shares, and recommendations for talents, magical objects and other rewards.
- **Installer** — SteamOS installer for the viewer, Steam shortcut, library artwork and optional in-game overlay.
- **Installer** — Mod Manager ZIP and automatic discovery of Steam libraries, including games on SD cards.
- **In-game** — In-game icons from the local installation and optional screenshot copies with Buddy visible.
- **Desktop + In-game** — Automatic run recording, compressed history, and a timeline for exploring builds and combat events.
- **Desktop** — Linux and macOS viewers with controller support, favorites, SSH libraries and offline browsing.
- **Installer** — Drag-to-install disk image for Apple silicon Macs.
- **Desktop + In-game** — Opt-in chapter backups, local whole-profile recovery, and separate retention settings for runs and saves.

[Unreleased]: https://github.com/pegasd/mod-ravenswatch-buddy/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/pegasd/mod-ravenswatch-buddy/releases/tag/v0.1.0
