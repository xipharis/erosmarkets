//! CU coverage comes from the workflow journeys themselves, without a second copy of them.
use litesvm::types::TransactionMetadata;
use std::{path::PathBuf, sync::OnceLock};

pub fn record(meta: &TransactionMetadata) {
    let native_mode = std::env::var_os("EROS_NATIVE_CU_CHECK").is_some();
    if !native_mode && std::env::var_os("EROS_ORACLE_CU_CHECK").is_none() {
        return;
    }
    // Include the complete transaction, including any forwarder and signature verification.
    assert!(
        meta.compute_units_consumed <= 1_260_000,
        "oracle transaction lacks 10% CU headroom: {}",
        meta.compute_units_consumed
    );
    let oracle = eros_oracle::ID.to_string();
    let venue = eros_venue::ID.to_string();
    let native = eros_native::ID.to_string();
    let mut stack: Vec<(String, Option<String>, Option<u64>, bool)> = Vec::new();
    let mut measured = false;
    for log in &meta.logs {
        if let Some(rest) = log.strip_prefix("Program ") {
            if let Some((program, _)) = rest.split_once(" invoke [") {
                stack.push((program.into(), None, None, program == native));
            } else if let Some((program, units)) = rest.split_once(" consumed ") {
                if let Some(frame) = stack.last_mut().filter(|f| f.0 == program) {
                    frame.2 = units.split_whitespace().next().and_then(|s| s.parse().ok());
                }
            } else if let Some(program) = rest.strip_suffix(" success") {
                if let Some((program, name, units, native_path)) = stack.pop_if(|f| f.0 == program)
                {
                    if native_path {
                        if let Some(parent) = stack.last_mut() {
                            parent.3 = true;
                        }
                    }
                    if let (Some(name), Some(units)) = (name, units) {
                        let prefix = if native_mode && program == native {
                            "eros_native"
                        } else if program == oracle && (!native_mode || native_path) {
                            "eros_oracle"
                        } else if program == venue && !native_mode {
                            "eros_venue"
                        } else {
                            continue;
                        };
                        let mut snake = String::new();
                        for (i, c) in name.chars().enumerate() {
                            if c.is_ascii_uppercase() && i != 0 {
                                snake.push('_');
                            }
                            snake.push(c.to_ascii_lowercase());
                        }
                        let key = if native_mode && program == oracle {
                            format!("{prefix}::{snake}_spot")
                        } else {
                            format!("{prefix}::{snake}")
                        };
                        if std::env::var_os("EROS_CU_WRITE").is_none()
                            && std::env::var_os("EROS_CU_REPORT").is_none()
                        {
                            static SNAPSHOT: OnceLock<serde_json::Value> = OnceLock::new();
                            let snapshot = SNAPSHOT.get_or_init(|| {
                                let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
                                    if native_mode {
                                        "../../snapshots/native-cu.json"
                                    } else {
                                        "../../snapshots/oracle-cu.json"
                                    },
                                );
                                serde_json::from_slice(
                                    &std::fs::read(path)
                                        .expect("run cu-check.sh with EROS_CU_WRITE=1"),
                                )
                                .unwrap()
                            });
                            let pinned = snapshot["units"][&key]
                                .as_u64()
                                .unwrap_or_else(|| panic!("unmeasured instruction {key}"));
                            assert!(
                                units <= pinned.saturating_mul(105) / 100,
                                "{key}: {units} CU exceeds snapshot {pinned} + 5%"
                            );
                        }
                        println!(
                            "{} {key} {units}",
                            if native_mode {
                                "EROS_NATIVE_CU"
                            } else {
                                "EROS_ORACLE_CU"
                            }
                        );
                        measured = true;
                    }
                }
            }
        }
        if let Some(name) = log.strip_prefix("Program log: Instruction: ") {
            if let Some(frame) = stack.last_mut() {
                frame.1 = Some(name.into());
            }
        }
    }
    if measured {
        println!(
            "{} {}",
            if native_mode {
                "EROS_NATIVE_TX_CU"
            } else {
                "EROS_ORACLE_TX_CU"
            },
            meta.compute_units_consumed
        );
    }
}
