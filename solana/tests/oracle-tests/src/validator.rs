//! Optional real-validator transport for the CP08 lifecycle's existing instruction builders.
//! Every transaction lands on RPC; the LiteSVM mirror is refreshed from those real accounts.
use base64::{engine::general_purpose::STANDARD, Engine};
use litesvm::LiteSVM;
use serde_json::{json, Value};
use solana_address::Address as Pk;
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

pub struct Validator {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Validator {
    pub fn start(payer: Pk, upgrade: Pk) -> (Self, Value) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut child = Command::new(root.join("packages/pricefeed/node_modules/.bin/node"))
            .arg(root.join("solana/scripts/native_validator.ts"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start native validator driver");
        let mut driver = Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        };
        let result = driver
            .call(json!({"op":"start", "payer":payer.to_string(), "upgrade":upgrade.to_string()}));
        (driver, result)
    }

    pub fn call(&mut self, request: Value) -> Value {
        serde_json::to_writer(&mut self.input, &request).unwrap();
        self.input.write_all(b"\n").unwrap();
        self.input.flush().unwrap();
        let mut line = String::new();
        assert!(
            self.output.read_line(&mut line).unwrap() != 0,
            "validator driver stopped"
        );
        let response: Value = serde_json::from_str(&line).expect("validator NDJSON response");
        assert_eq!(
            response["ok"], true,
            "validator rejected {}: {}",
            request["op"], response
        );
        response
    }
}

impl Drop for Validator {
    fn drop(&mut self) {
        // EOF makes the driver stop only its own validator and remove its disposable ledger.
        let _ = self.input.write_all(b"{\"op\":\"close\"}\n");
        let _ = self.input.flush();
        let _ = self.child.wait();
    }
}

pub fn clock(svm: &mut LiteSVM, response: &Value) {
    let mut clock: anchor_lang::solana_program::clock::Clock = svm.get_sysvar();
    clock.slot = response["clock"]["slot"].as_u64().unwrap();
    clock.unix_timestamp = response["clock"]["unixTimestamp"].as_i64().unwrap();
    svm.set_sysvar(&clock);
}

pub fn account(svm: &mut LiteSVM, key: Pk, value: &Value) {
    let account = if value.is_null() {
        solana_account::Account::default()
    } else {
        solana_account::Account {
            lamports: value["lamports"].as_u64().unwrap(),
            data: STANDARD.decode(value["data"][0].as_str().unwrap()).unwrap(),
            owner: value["owner"].as_str().unwrap().parse().unwrap(),
            executable: value["executable"].as_bool().unwrap(),
            rent_epoch: value["rentEpoch"].as_u64().unwrap(),
        }
    };
    svm.set_account(key, account).unwrap();
}
