// SPDX-License-Identifier: GPL-3.0-or-later
//! Übersetzt den Flugcode des C-Originals zu einer ladbaren Bibliothek für Vergleichstests.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const FLAGS: &[&str] = &[
    "-std=gnu17",
    "-O2",
    "-fPIC",
    "-w",
    "-ffp-contract=off",
    "-funsigned-char", // `char` wie auf dem ARM
    "-fshort-enums",   // Aufbau der Konfigurationsgruppen wie auf dem ARM
    // Modulinterne Funktionen und Variablen bleiben einzeln erhalten und aufrufbar.
    "-fno-inline",
    "-fno-ipa-sra",
    "-fno-ipa-cp",
    "-fno-ipa-icf",
    "-fno-ipa-ra",
    "-fno-partial-inlining",
    "-fno-toplevel-reorder",
    "-ffunction-sections",
    "-fdata-sections",
    "-fno-common",
    "-DUNIT_TEST",
    "-DUSE_DSHOT",
    "-DTARGET_FLASH_SIZE=2048",
    "-DHSE_VALUE=8000000",
    "-D_GNU_SOURCE",
    "-DSITL",
    "-DSIMULATOR",
    "-DSIMULATOR_BUILD",
    "-DFC_VERSION_PATCH_LEVEL=2",
    "-D__FORKNAME__=\"betaflight\"",
    "-D__TARGET__=\"SITL\"",
    "-D__MCU_NAME__=\"SIMULATOR\"",
    "-D__REVISION__=\"norevision\"",
    "-D__FC_VERSION__=\"2026.12.2\"",
];

/// Dateien, die sich wie auf dem Board verhalten sollen, siehe shim/platform.h.
const BOARD_BEHAVIOUR: &[&str] = &[
    "flight/imu.c",
    "sensors/gyro.c",
    "sensors/acceleration_init.c",
    "msp/msp.c",
];

/// Lässt unter `UNIT_TEST` Teile weg: die Systemangaben und das Einsammeln der Messwerte.
const WITHOUT_UNIT_TEST: &[&str] = &["blackbox/blackbox.c", "cms/cms.c"];

/// Menü im vollen Bau: C-Fehler, die Rust behebt, sind hier ebenfalls behoben, damit jeder Schritt vergleichbar
/// bleibt (F-097 bis F-102 in spec/c-findings.md). Speichern und Neustart zählen nur mit. Am Ende steht Code, der
/// Zustand für den Test liest.
const CMS_FIXES: &[(&str, &[(&str, &str)])] = &[
    (
        "cms/cms.c",
        &[
            ("uint8_t runtimeEntryFlags[", "uint16_t runtimeEntryFlags["),
            ("bool selectedRow, uint8_t *flags", "bool selectedRow, uint16_t *flags"),
            ("*ptr->val += ptr->step;", "*ptr->val = MIN((int64_t)*ptr->val + ptr->step, (int64_t)ptr->max);"),
            ("*ptr->val -= ptr->step;", "*ptr->val = MAX((int64_t)*ptr->val - ptr->step, (int64_t)ptr->min);"),
            (
                "currentTimeUs > lastPolledUs + CMS_POLL_INTERVAL_US",
                "(uint32_t)(currentTimeUs - lastPolledUs) > CMS_POLL_INTERVAL_US",
            ),
            ("currentTimeMs = currentTimeUs / 1000;", "currentTimeMs = millis();"),
            ("saveConfigAndNotify();", "bf_cms_saves++;"),
            ("systemReset();", "bf_cms_resets++;"),
            ("displayPort_t *pCurrentDisplay;", "displayPort_t *pCurrentDisplay; uint32_t bf_cms_saves, bf_cms_resets;"),
            (
                "if (displayWasCleared && leftMenuColumn > 0) {",
                "static bool arrows; arrows |= displayWasCleared; if (arrows && leftMenuColumn > 0) { arrows = false;",
            ),
            (
                "#endif // CMS",
                "const char *bf_cms_row(void) { return cmsInMenu && currentCtx.menu ? pageTop[currentCtx.cursorRow].text : NULL; }\n\
                 void bf_cms_start(const CMS_Menu *menu) { cmsMenuOpen(); currentCtx = (cmsCtx_t){ NULL, 0, 0 }; menuStackIdx = 0; cmsMenuChange(pCurrentDisplay, menu); }\n\
                 #endif // CMS",
            ),
        ],
    ),
    (
        "cms/cms_menu_osd.c",
        &[(
            "#ifdef USE_OSD_PROFILES\n    osdConfig_osdProfileIndex = osdConfig()->osdProfileIndex;",
            "    osdMenuBackgroundType = osdConfig()->cms_background_type;\n#ifdef USE_OSD_PROFILES\n    osdConfig_osdProfileIndex = osdConfig()->osdProfileIndex;",
        )],
    ),
];

/// Dateisystem: Fehler F-111 (Löschen einer leeren Datei), F-112 (Suche hinter dem freien Bereich) und F-125 (Schreiben im letzten Sektor) wie in Rust
/// behoben.
const FAT_FIXES: &[(&str, &str)] = &[
    (
        "|| offsetOfEndOfSector < file->logicalSize",
        "|| offsetOfStartOfSector < file->logicalSize",
    ),
    (
        "                if (opState->endCluster) {",
        "                if (!opState->startCluster) { opState->phase = AFATFS_TRUNCATE_FILE_SUCCESS; } else if (opState->endCluster) {",
    ),
    (
        "            *cluster = roundUpTo(*cluster, jump);",
        "            *cluster = roundUpTo(*cluster, jump); afatfs_getFATPositionForCluster(*cluster, &fatSectorIndex, &fatSectorEntryIndex);",
    ),
    (
        "MIN(file->cursorOffset + offset, file->logicalSize), NULL);\n            }",
        "MIN(file->cursorOffset + offset, file->logicalSize) - file->cursorOffset, NULL);\n            }",
    ),
];

/// ExpressLRS: MSP-Antworten in einem eigenen Puffer (F-116) und nur, wenn es eine gibt (F-117)
const ELRS_FIXES: &[(&str, &[(&str, &str)])] = &[
    (
        "rx/expresslrs_telemetry.c",
        &[
            (
                "static uint8_t mspFrameSize = 0;",
                "static uint8_t mspFrameSize = 0; static uint8_t bf_msp_frame[CRSF_FRAME_SIZE_MAX];",
            ),
            (
                "mspFrameSize = getCrsfMspFrame(tlmBuffer, payload, payloadSize);",
                "mspFrameSize = getCrsfMspFrame(bf_msp_frame, payload, payloadSize); mspReplyPending = true;",
            ),
            (
                "handleCrsfMspFrameBuffer(&bufferMspResponse);\n            mspReplyPending = true;",
                "handleCrsfMspFrameBuffer(&bufferMspResponse);",
            ),
            (
                "*nextPayloadSize = mspFrameSize;\n        *payloadData = tlmBuffer;",
                "*nextPayloadSize = mspFrameSize;\n        *payloadData = bf_msp_frame;",
            ),
        ],
    ),
    // F-118: 256 passt nicht in uint8_t
    (
        "rx/expresslrs.c",
        &[
            (
                "telemetryBurstMax = TELEM_MIN_LINK_INTERVAL * hz / currTlmDenom / 1000U;",
                "uint32_t bf_burst = TELEM_MIN_LINK_INTERVAL * hz / currTlmDenom / 1000U; telemetryBurstMax = bf_burst > 255 ? 255 : bf_burst;",
            ),
            ("--telemetryBurstMax;", "telemetryBurstMax = bf_burst - 1;"),
        ],
    ),
];

/// Ersetzt `name` in `files` durch eine Kopie mit den Änderungen.
fn fix_source(
    root: &Path,
    out: &Path,
    name: &str,
    changes: &[(&str, &str)],
    files: &mut [PathBuf],
) {
    let from = root.join("src/main").join(name);
    let mut text = std::fs::read_to_string(&from).expect(name);
    for (old, new) in changes {
        assert!(text.contains(old), "{name}: {old} fehlt");
        text = text.replace(old, new);
    }
    let to = out.join("fixed").join(name);
    std::fs::create_dir_all(to.parent().expect(name)).expect(name);
    std::fs::write(&to, text).expect(name);
    let slot = files.iter_mut().find(|f| **f == from).expect(name);
    *slot = to;
}

fn run(cmd: &mut Command) {
    match cmd.output() {
        Ok(out) if out.status.success() => {}
        Ok(out) => panic!("{cmd:?}\n{}", String::from_utf8_lossy(&out.stderr)),
        Err(e) => panic!("{cmd:?}: {e}"),
    }
}

fn main() {
    println!("cargo::rerun-if-env-changed=BF_REF");
    println!("cargo::rerun-if-changed=shim");
    println!("cargo::rerun-if-changed=shim-dev");
    println!("cargo::rerun-if-changed=shim-full");
    println!("cargo::rerun-if-changed=shim-spi");
    println!("cargo::rerun-if-changed=shim-4way");
    println!("cargo::rerun-if-changed=shim-fat");
    println!("cargo::rerun-if-changed=shim-elrs");
    println!("cargo::rerun-if-changed=build.rs");
    let here = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let root = match env::var("BF_REF") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => here.join("../../ref/betaflight"),
    };
    let sources = include_str!("shim/sources.txt");
    let mut files: Vec<PathBuf> = sources
        .lines()
        .map(|l| {
            let main = root.join("src/main").join(l);
            if main.is_file() {
                main
            } else {
                root.join("lib/main").join(l)
            }
        })
        .collect();
    files.extend(
        ["platform.c", "scheduler.c", "pg.c", "fields.c"].map(|f| here.join("shim").join(f)),
    );
    let includes: Vec<String> = [here.join("shim")]
        .into_iter()
        .chain(
            [
                "src/main",
                "src/platform/SIMULATOR",
                "src/platform/SIMULATOR/include",
                "lib/main/dyad",
                "lib/modules/mavlink",
                "lib/main/google/olc",
            ]
            .map(|d| root.join(d)),
        )
        .map(|d| format!("-I{}", d.display()))
        .collect();

    let ld = root.join("src/platform/SIMULATOR/link/sitl.ld");
    build(&out, "bf_fc", &files, &includes, &ld);

    // Derselbe Flugcode mit allen Funktionen, siehe shim-full/target.h
    let mut all = files.clone();
    all.extend(
        [
            "telemetry/crsf.c",
            "telemetry/ghst.c",
            "telemetry/srxl.c",
            "drivers/compass/compass_virtual.c",
        ]
        .map(|f| root.join("src/main").join(f)),
    );
    all.push(here.join("shim/data.c"));
    all.push(here.join("shim/osd.c"));
    all.push(here.join("shim/nav.c"));
    let mut full = includes.clone();
    if let Some(first) = full.first_mut() {
        *first = format!("-I{}", here.join("shim-full").display());
    }
    for (name, changes) in CMS_FIXES {
        fix_source(&root, &out, name, changes, &mut all);
    }
    build(&out, "bf_full", &all, &full, &ld);

    // Bausteintreiber mit eigenem target.h, siehe shim-dev/target.h
    let shim = here.join("shim-dev");
    let mut files: Vec<PathBuf> = include_str!("shim-dev/sources.txt")
        .lines()
        .map(|l| root.join("src/main").join(l))
        .collect();
    files.push(shim.join("bus.c"));
    let mut includes = includes;
    if let Some(first) = includes.first_mut() {
        *first = format!("-I{}", shim.display());
    }
    build(&out, "bf_dev", &files, &includes, &ld);

    // Flash-Speicher, Flash-Dateisystem und OSD-Baustein, siehe shim-spi/bus.c
    let shim = here.join("shim-spi");
    let mut files: Vec<PathBuf> = include_str!("shim-spi/sources.txt")
        .lines()
        .map(|l| root.join("src/main").join(l))
        .collect();
    files.push(shim.join("bus.c"));
    if let Some(first) = includes.first_mut() {
        *first = format!("-I{}", shim.display());
    }
    build(&out, "bf_spi", &files, &includes, &ld);

    // Dateisystem der Speicherkarte, einmal mit behobenen Fehlern und einmal unverändert, siehe shim-fat/fat.c
    let shim = here.join("shim-fat");
    let name = "io/asyncfatfs/asyncfatfs.c";
    let mut fixed = [root.join("src/main").join(name)];
    fix_source(&root, &out, name, FAT_FIXES, &mut fixed);
    let files = [
        shim.join("fat.c"),
        shim.join("log.c"),
        root.join("src/main/io/asyncfatfs/fat_standard.c"),
    ];
    let mut fat = includes.clone();
    if let Some(first) = fat.first_mut() {
        *first = format!("-I{}", shim.display());
    }
    fat.push(format!(
        "-I{}",
        root.join("src/main/io/asyncfatfs").display()
    ));
    build(&out, "bf_fat_orig", &files, &fat, &ld);
    fat.insert(0, format!("-I{}", out.join("fixed").display()));
    build(&out, "bf_fat", &files, &fat, &ld);

    // Kartentreiber am SPI, mit behobenem F-113, siehe shim-fat/sd.c
    let name = "drivers/sdcard_spi.c";
    let mut files = [
        root.join("src/main").join(name),
        root.join("src/main/drivers/sdcard.c"),
        root.join("src/main/drivers/sdcard_standard.c"),
        shim.join("sd.c"),
    ];
    let changes = [("uint8_t cmdResponse;", "uint8_t cmdResponse = 0xFF;")];
    fix_source(&root, &out, name, &changes, &mut files);
    fat.push(format!("-I{}", root.join("src/main/drivers").display()));
    build(&out, "bf_sd", &files, &fat, &ld);

    // ExpressLRS am SPI: Version 3 und 4, je mit und ohne den Funkbaustein, siehe shim-elrs/elrs.c
    let shim = here.join("shim-elrs");
    let main = root.join("src/main");
    let mut files: Vec<PathBuf> = [
        "rx/expresslrs_common.c",
        "rx/expresslrs_telemetry.c",
        "rx/expresslrs.c",
        "rx/rx_spi_common.c",
        "drivers/rx/expresslrs_driver.c",
        "drivers/rx/rx_spi.c",
        "common/filter.c",
        "common/maths.c",
    ]
    .map(|f| main.join(f))
    .into_iter()
    .chain([shim.join("elrs.c"), main.join("drivers/rx/rx_sx1280.c")])
    .collect();
    for (name, changes) in ELRS_FIXES {
        fix_source(&root, &out, name, changes, &mut files);
    }
    let mut elrs = includes.clone();
    if let Some(first) = elrs.first_mut() {
        *first = format!("-I{}", shim.display());
    }
    for (version, flag) in [("3", "-DBF_ELRS=3"), ("4", "-DUSE_ELRSV4")] {
        let mut flags = elrs.clone();
        flags.push(flag.into());
        build(&out, &format!("bf_elrs{version}"), &files, &flags, &ld);
        flags.push("-DBF_NO_CHIP".into());
        let link = files.split_last().map_or(&files[..], |(_, rest)| rest);
        build(&out, &format!("bf_elrs{version}_link"), link, &flags, &ld);
    }

    // ESC-Durchleitung, einmal mit und einmal ohne SimonK, siehe shim-4way/target.h
    let shim = here.join("shim-4way");
    let main = root.join("src/main/io");
    let files = [
        main.join("serial_4way.c"),
        main.join("serial_4way_avrootloader.c"),
        main.join("serial_4way_stk500v2.c"),
        shim.join("line.c"),
    ];
    if let Some(first) = includes.first_mut() {
        *first = format!("-I{}", shim.display());
    }
    build(&out, "bf_4way", &files, &includes, &ld);
    includes.push("-DBF_ONLY_BLHELI".into());
    build(&out, "bf_4way_blheli", &files, &includes, &ld);
}

fn build(out: &Path, name: &str, files: &[PathBuf], includes: &[String], ld: &Path) {
    let next = AtomicUsize::new(0);
    let jobs = env::var("NUM_JOBS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(4);
    let object = |i: usize| out.join(format!("{name}_{i}.o"));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(file) = files.get(i) else { return };
                let board = BOARD_BEHAVIOUR.iter().any(|b| file.ends_with(b));
                let plain = WITHOUT_UNIT_TEST.iter().any(|b| file.ends_with(b));
                run(Command::new("gcc")
                    .args(FLAGS)
                    .args(board.then_some("-DBF_BOARD_BEHAVIOUR"))
                    .args(plain.then_some("-UUNIT_TEST"))
                    .args(includes)
                    .arg("-c")
                    .arg(file)
                    .arg("-o")
                    .arg(object(i)));
            });
        }
    });
    run(Command::new("gcc")
        .arg("-shared")
        .arg("-o")
        .arg(out.join(format!("{name}.so")))
        .args((0..files.len()).map(object))
        .args(["-Wl,-Bsymbolic,--gc-sections,-z,defs", "-T"])
        .arg(ld)
        .arg("-lm"));
}
