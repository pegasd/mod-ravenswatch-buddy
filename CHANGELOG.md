# Changelog

## [Unreleased]

### Added

- **Desktop + In-game** — Record teammates’ heroes and health when Bridge can verify the full party. Switch heroes in Run History to see their health. Ally damage stays unavailable unless the game provides a separate, verified score.

### Changed

- **In-game** — Reduce redundant co-op recording writes while keeping clock updates, gameplay changes and the last sample before each change.
- **CLI** — Include co-op menus and verified local picks in replay audits. Measure starting talent latency against the actual hand.

### Fixed

- **In-game** — Keep checking verified local choices when a teammate leaves. Discard old ally health and recheck the roster on return.
- **CLI** — Report reduced co-op parties and recognize fully verified teammate scores.

- **Desktop** — Name co-op heroes entering Death’s Door or returning to positive health when the roster and health change agree. Keep feather use separate from revivals and ignore expired timers without recovery.
- **In-game** — Recheck local co-op windows while reward cards and dialogues load, including Grimoire choices.
- **CLI** — Use the singular for the last shared feather in party reports.

- **Desktop + In-game** — Recognize co-op defeats when the whole party stays down after Death’s Door and the game exits between samples of the loss signal.
- **In-game** — Check for local co-op dialogue changes between polls and keep searching quickly while the selection window is visible.
- **Desktop + CLI** — Recover verified local Sandman purchases, talent upgrades and supported corpse gains in co-op, including after a pause.
- **CLI** — Include the initial menu scan when measuring time to confirmed advice.

- **Desktop + In-game** — Recognize co-op defeats when the game confirms the loss, everyone is down and no feathers remain. This also applies to existing recordings with the same evidence.
- **In-game** — Look for reward and shop menus during loading. Give starting talents time to show their actual rarities before falling back to the fixed list.
- **Desktop + In-game** — Keep provisional starter lists out of the timeline while confirming cards. Show equal talent choices in replay advice and include verified co-op corpse offers in Run History.
- **CLI** — Report equal picks and skip temporary empty recommendations while cards are loading.

- **In-game** — Restore co-op advice for local chests, Grimoire rewards, Sandman purchases, late talent rerolls and known refugee or corpse offers. Ignore detached menus and wait for rerolled cards to settle.
- **In-game** — Give advice for a single consumable, including when a heal would be wasted at full health.
- **In-game** — Apply Dreamcatcher discounts to prices and affordability checks for Lise, Afiong, Fedelma and Finn. Calculate Finn’s two-talent price separately so rounding matches the full trade.

## [0.4.1] - 2026-12-24

Buddy starts preparing the overlay while your chapter loads and checks for choices more often. Resuming a run after Save & Quit also keeps your history together when you collect Hourglass rewards right away.

### Changed

- **In-game** — Long hints wrap upward above the minimap. The speed bonus now reads “Attack speed”. [#122](https://github.com/pegasd/mod-ravenswatch-buddy/pull/122) [#123](https://github.com/pegasd/mod-ravenswatch-buddy/pull/123)

### Fixed

- **In-game** — Show the ready banner at the first main menu and clear it when loading begins. Dismiss the Hourglass reminder after opening rewards or 12 seconds, even with the chapter clock paused. [#123](https://github.com/pegasd/mod-ravenswatch-buddy/pull/123) [#126](https://github.com/pegasd/mod-ravenswatch-buddy/pull/126)
- **In-game** — Keep resumed solo chapters linked when early Hourglass rewards change your level or shard count. Skip the reminder if you already collected the shards. [#125](https://github.com/pegasd/mod-ravenswatch-buddy/pull/125)
- **In-game** — Check for menus between regular updates, recheck offers on return visits and apply Dreamcatcher discounts to Arjan’s duplication price. [#122](https://github.com/pegasd/mod-ravenswatch-buddy/pull/122) [#124](https://github.com/pegasd/mod-ravenswatch-buddy/pull/124) [#127](https://github.com/pegasd/mod-ravenswatch-buddy/pull/127)
- **In-game** — On SteamOS and Linux, Auto now finds Steam’s enabled PNG folder when Buddy has no folder set and the location is unambiguous. Steam keeps the originals. [#127](https://github.com/pegasd/mod-ravenswatch-buddy/pull/127)

[Full changelog](https://github.com/pegasd/mod-ravenswatch-buddy/compare/v0.4.0...v0.4.1)

## [0.4.0] - 2026-12-24

Buddy now runs alongside Ravenswatch without a mod manager. Start the game, get suggestions during your run and follow along from another computer. The gaming device records even when Desktop Buddy is closed.

### Added

- **Desktop + In-game** — Standalone Bridge reads your build, modifiers, game clock and damage from the running game. It requires a clean installation of **Ravenswatch 1.06.02.03.27532**. [#100](https://github.com/pegasd/mod-ravenswatch-buddy/pull/100)
- **Desktop** — Configure the overlay, optional solo backups, retention and Linux screenshot copies with a controller, keyboard or mouse. Apply settings to one device locally or over SSH, then restart the game. [#107](https://github.com/pegasd/mod-ravenswatch-buddy/pull/107)
- **Desktop + In-game** — Check Bridge status in Settings. On Windows you can also start recording an open game from there. [#110](https://github.com/pegasd/mod-ravenswatch-buddy/pull/110) [#116](https://github.com/pegasd/mod-ravenswatch-buddy/pull/116)
- **In-game** — Talent advice recognizes 39 more combinations across all 13 heroes and accounts for unlock ranks. [#120](https://github.com/pegasd/mod-ravenswatch-buddy/pull/120)
- **Desktop + In-game** — See more precise refugee trade costs, confirmed exchanges and boss fight times. The Chronicle records completed melodies without interrupting play. [#105](https://github.com/pegasd/mod-ravenswatch-buddy/pull/105) [#118](https://github.com/pegasd/mod-ravenswatch-buddy/pull/118)

### Changed

- **Installer** — On SteamOS, open the self-contained `.desktop` installer. With Steam closed it can fill empty launch options. When upgrading, disable the old collector and replace its launch command using the setup instructions. Custom commands stay untouched. [#101](https://github.com/pegasd/mod-ravenswatch-buddy/pull/101) [#109](https://github.com/pegasd/mod-ravenswatch-buddy/pull/109)
- **Installer** — Windows Setup installs the viewer and Bridge by default. Start **Ravenswatch with Buddy** from the Start menu. Windows support is experimental and the portable ZIP has been retired. [#109](https://github.com/pegasd/mod-ravenswatch-buddy/pull/109)
- **Desktop + In-game** — Unsupported game updates pause recording, the overlay and automatic backups. You can still play. Buddy checks again at the next launch. [#108](https://github.com/pegasd/mod-ravenswatch-buddy/pull/108)
- **Desktop + In-game** — Co-op talent advice checks who owns the menu. Teammate details and end-of-run detection can still be incomplete. [#119](https://github.com/pegasd/mod-ravenswatch-buddy/pull/119)

### Fixed

- **In-game** — The overlay follows Steam’s display in Game Mode. Choice suggestions update faster and stale cards clear after spending a Star. [#114](https://github.com/pegasd/mod-ravenswatch-buddy/pull/114) [#119](https://github.com/pegasd/mod-ravenswatch-buddy/pull/119)
- **In-game** — Sandman suggestions account for confirmed free Dreamcatcher purchases and return to discounted prices afterward. [#111](https://github.com/pegasd/mod-ravenswatch-buddy/pull/111)
- **Desktop** — Matching chapters stay together across Save & Quit, while restored saves start separate runs. Improved solo victory detection and damage tracking across transformations. [#102](https://github.com/pegasd/mod-ravenswatch-buddy/pull/102) [#112](https://github.com/pegasd/mod-ravenswatch-buddy/pull/112) [#113](https://github.com/pegasd/mod-ravenswatch-buddy/pull/113)
- **Desktop** — Verified ally artwork stays visible at results, and the Chronicle identifies a teammate’s downs and revivals when the evidence is clear. [#117](https://github.com/pegasd/mod-ravenswatch-buddy/pull/117)

[Full changelog](https://github.com/pegasd/mod-ravenswatch-buddy/compare/v0.3.0...v0.4.0)

## [0.3.0] - 2026-12-23

Private co-op comes to Buddy. Open the map to see how much damage your teammates dealt this chapter, then review the fight from your recording in Run History. We tested a SteamOS host with a Windows teammate. Windows co-op still needs a live test with the release installer.

### Added

- **In-game** — See observed ally damage on the map and party Death’s Door alerts during combat. Each player who wants a recording launches Buddy locally. [#74](https://github.com/pegasd/mod-ravenswatch-buddy/pull/74)
- **Desktop** — Switch players in Run History with **P** or the controller’s View, Share or − button. Ally totals can miss hits. The build and Chronicle follow your own hero. [#76](https://github.com/pegasd/mod-ravenswatch-buddy/pull/76)
- **CLI** — Compare observations with `ravenswatch-buddy party <recording>`. **Keep raw and synced recordings private.** They can contain lobby display names, including those of teammates without Buddy. The report omits names and account IDs. [#74](https://github.com/pegasd/mod-ravenswatch-buddy/pull/74)
- **In-game** — After an early boss victory, look for a blue Hourglass of Dreams reminder near Sandman. Reroll advice also stands out in blue. [#83](https://github.com/pegasd/mod-ravenswatch-buddy/pull/83) [#87](https://github.com/pegasd/mod-ravenswatch-buddy/pull/87)

### Changed

- **Desktop + In-game** — **Close the game and viewer before upgrading.** Buddy moves managed data into [native per-user folders](https://github.com/pegasd/mod-ravenswatch-buddy/blob/v0.3.0/README.md#where-buddy-stores-your-data) and verifies copies before removing originals. Allow space for a second copy. Portable Windows data stays beside the app. [#92](https://github.com/pegasd/mod-ravenswatch-buddy/pull/92)
- **Desktop** — Find devices and settings in the header and shortcuts under **?**. View difficulty and modifiers together. Stepping through offers keeps your build in place. [#73](https://github.com/pegasd/mod-ravenswatch-buddy/pull/73) [#89](https://github.com/pegasd/mod-ravenswatch-buddy/pull/89)
- **Desktop** — Remote libraries share artwork. Forgetting a device removes its local cache. Large transfers have limits, and partial refreshes leave other devices accessible. [#64](https://github.com/pegasd/mod-ravenswatch-buddy/pull/64) [#72](https://github.com/pegasd/mod-ravenswatch-buddy/pull/72)
- **Desktop + In-game** — Suggestions weigh talent rarity, specific combinations, health and feather reserves. Co-op spending and picks require clearer evidence before Buddy credits them to you. [#68](https://github.com/pegasd/mod-ravenswatch-buddy/pull/68) [#76](https://github.com/pegasd/mod-ravenswatch-buddy/pull/76)
- **Installer** — On Windows, select both components and use **Ravenswatch with Buddy** to play and record. The portable ZIP is viewer-only. Windows uses standard telemetry, so some randomized choices and shop advice may be missing. Linux enhanced telemetry grants native access to every loaded mod. Enable it only with trusted mods. [#95](https://github.com/pegasd/mod-ravenswatch-buddy/pull/95)

### Fixed

- **Desktop + In-game** — Keep more solo runs together across chapter loads, resumed levels and the epilogue. Recover item stacks and talent order without counting restored pickups twice. [#77](https://github.com/pegasd/mod-ravenswatch-buddy/pull/77) [#84](https://github.com/pegasd/mod-ravenswatch-buddy/pull/84) [#86](https://github.com/pegasd/mod-ravenswatch-buddy/pull/86) [#91](https://github.com/pegasd/mod-ravenswatch-buddy/pull/91)
- **Desktop + In-game** — Handle later-level checkpoints and keep solo restore and backup logic out of co-op. **Backups are opt-in. Restoring on Linux replaces the entire profile, including permanent progression.** Buddy keeps a recovery copy. [#75](https://github.com/pegasd/mod-ravenswatch-buddy/pull/75) [#76](https://github.com/pegasd/mod-ravenswatch-buddy/pull/76) [#77](https://github.com/pegasd/mod-ravenswatch-buddy/pull/77)
- **Desktop + In-game** — Keep Wukong’s build through Transfiguration and recognize Scarlet’s Evisceration in choices and older recordings. [#85](https://github.com/pegasd/mod-ravenswatch-buddy/pull/85) [#93](https://github.com/pegasd/mod-ravenswatch-buddy/pull/93)
- **In-game** — Keep local ability icons when Gamescope changes resolution, show a lock before Ultimate unlocks and accept Steam captures with two extra scanlines. [#94](https://github.com/pegasd/mod-ravenswatch-buddy/pull/94) [#96](https://github.com/pegasd/mod-ravenswatch-buddy/pull/96)
- **Desktop** — Windows viewers open without a console, support XInput controllers and use the system OpenSSH client. [#62](https://github.com/pegasd/mod-ravenswatch-buddy/pull/62) [#63](https://github.com/pegasd/mod-ravenswatch-buddy/pull/63) [#95](https://github.com/pegasd/mod-ravenswatch-buddy/pull/95)

[Full comparison](https://github.com/pegasd/mod-ravenswatch-buddy/compare/v0.2.0...v0.3.0)

## [0.2.0] - 2026-12-20

Windows x64 support debuts in this release with an experimental installer and a portable desktop viewer. Run History can now follow a run across devices, and Buddy weighs your recent damage, modifiers and Dream Shards when recommending picks.

### Added

- **Desktop** — Run History shows Damage, Crit Chance and Crit Damage at the selected moment when recorded. The stat strip uses smaller text and wraps on narrow screens.
- **Desktop + In-game** — Run History shows difficulty and modifier badges beside each run when recorded. Hover over the badges or browse with the D-pad to see modifier effects.
- **Desktop** — A portable Windows x64 ZIP lets you browse runs and saves without installing Buddy. Move the folder to take your library, preferences and favorites with you.
- **Desktop + In-game** — At Sandman, Buddy compares confirmed unsold items against your Dream Shards. It shows the estimated price and remaining balance, or how much more to save. Run History shows the available stock and advice for supported recordings.
- **In-game** — Weigh Chapter of Dreams against your purchasing power and Aladdin’s Dream Wish cost. Golden Egg estimates use observed Sandman spending in the current chapter.
- **Installer** — Windows x64 Setup offers the desktop viewer, in-game overlay with automatic recording, or both. Choose the active mod manager profile and start **Ravenswatch with Buddy** from the Start menu.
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

- **Desktop** — Run History shares identical player snapshots and loads changed recordings in parallel, with at most three readers.
- **Desktop + In-game** — Talent, object and Sandman advice now accounts for active run modifiers. Buddy weighs Dash triggers with Light Feet, extra charges with Hyperactive, and shorter runs when saving shards. Rain of Stars can prompt you to reroll only if the game shows it as free.
- **Desktop + In-game** — Scarlet’s starting advice and damage projections respect Eternal Sun and Solar Eclipse. Healing, fountain and melody tips account for unavailable recovery options.
- **In-game** — Enhanced telemetry samples the solo hero’s magical objects and possible stack counts for diagnostics. These readings do not change recommendations or saved inventories.
- **CLI** — `inspect --diagnostics` shows experimental inventory readings. `regression` compares them with confirmed stacks and reports missing or conflicting values separately.
- **Desktop + In-game** — Sandman advice weighs guaranteed Shaping copies, talent upgrade value and Dreamcatcher purchase order. Buddy can suggest saving a small shortfall for a stronger purchase and checks Inflation against observed prices.
- **Desktop + In-game** — For regular talent picks at levels 7–9, Buddy weighs your remaining Stars against stronger unlocked options. Reroll advice includes a fallback from the current offer and reserves Stars for later picks.
- **Desktop** — Buddy opens a little taller on larger displays to give the footer more padding.
- **Installer** — On a fresh interactive Windows installation, Setup preselects Desktop Buddy and the overlay when it detects the mod manager CLI. Otherwise it selects Desktop Buddy alone.
- **Installer** — Releases include a single `SHA256SUMS` file covering all four downloads.
- **In-game** — Talent recommendations across all 13 heroes now weigh rarity and recent enemy damage. When enough data is available, the overlay estimates how much a talent could increase total damage and explains when its effect applies.
- **In-game** — When comparing Ace of Spades, King of Clubs and Jack of Diamonds, Buddy accounts for copies already held and how much damage each ability deals.
- **Desktop** — A more compact handheld layout leaves room for damage, talents, magical objects and the Chronicle together.

### Fixed

- **CLI** — Ignore stale or inconsistent end counters when reporting damage.
- **Desktop** — Run History counts the last hit between the final sample and the result screen when the combat counters agree. Earlier frames and verified damage from previous chapters stay intact.
- **Desktop** — All Devices now uses available pause logs and matching checkpoint clocks so duplicate caches and resumed chapters show the same play time as individual libraries.
- **Desktop** — Small and high-DPI windows fit the controls and footer. Resizing the Chronicle keeps the selected event in view, and off-screen rows skip text and icon rendering.
- **Desktop** — Chronicle combines simultaneous revival signals, skips unchanged cards during menu refreshes and stops treating sold shop slots as fresh rolls. New menus and rerolls stay visible.
- **In-game** — Talent rolls can still be recognized when the SDK briefly switches away from the solo hero. Buddy retries partial roster reads and refreshes held rarities after upgrades that leave the talent count unchanged.
- **CLI** — Coverage distinguishes verified Sandman slots from the hidden pool before a purchase. History and coverage resolve numbered talent upgrades using the recorded solo hero.
- **Desktop + In-game** — Run History counts both copies of a solo locked-chest pick when the key, two-Star cost, cards and opening agree. A single hero in a multiplayer session no longer implies double loot.
- **Desktop + In-game** — Recognize Beowulf’s Explosive Fire under its in-game controller name.
- **Desktop** — Early process-wide recordings split separate attempts after a confirmed restart. Complete starter menus and the equipped pick can identify heroes with shared starting talents.
- **Desktop + In-game** — A lost solo hero binding no longer substitutes projectile balances for Stars or shards. Buddy uses independently checked scene counters when available and keeps Armor from the game’s stat report.
- **CLI** — Recognize the remaining refugee scenario names in recorded dialogue outcomes.
- **Desktop + In-game** — Shylock trades invalidate stale inventory totals. Run History discounts sold Raven objects when the payment and cooldown change agree. Camp hints no longer suggest unrelated talent resets.
- **In-game** — Keep counting solo item grants and registrations when the SDK temporarily follows a projectile instead of the hero.
- **Desktop** — Run History recovers missing solo items from confirmed picks and purchases, orders talents newest first when recorded, and skips redundant “Learned” entries when rebuilding a hero.
- **Desktop + In-game** — Pied Piper's projectiles no longer cause Buddy to lose his identity and ability icons mid-chapter in solo runs.
- **In-game** — The overlay keeps the last confirmed Ultimate icon during a player tracking gap and shows verified item offers in menu order with icons when it can't rank them.
- **Desktop** — Run History hides outdated item offers and advice after a paid reroll until the recording shows the replacement cards.
- **CLI** — `choices` marks stale item offers in older recordings as `awaiting_reroll`. The regression audit still reports the original mismatch.
- **CLI** — Choice reports and regression checks now use the same solo hero recovery as Run History. Missing player data no longer looks like a Star spend or produces advice from unverified balances.
- **Desktop + In-game** — Match resumed chapters consistently in Run History and All Devices, even if a save finishes writing late. Conflicting checkpoints, restored saves and ambiguous retries stay separate.
- **Desktop + In-game** — Keep the confirmed solo hero when the game loses track of the player mid-chapter. Run History retains the last verified build and applies confirmed picks. Missing balances stay blank and matching Save & Quit checkpoints can still link to the run.
- **Installer** — Windows can remove the application and shortcuts if the original game, mod manager profile or CLI is missing. Buddy asks before leaving the mod in place.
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

[Unreleased]: https://github.com/pegasd/mod-ravenswatch-buddy/compare/v0.4.1...HEAD
[0.4.1]: https://github.com/pegasd/mod-ravenswatch-buddy/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/pegasd/mod-ravenswatch-buddy/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/pegasd/mod-ravenswatch-buddy/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/pegasd/mod-ravenswatch-buddy/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/pegasd/mod-ravenswatch-buddy/releases/tag/v0.1.0
