use std::io::Write;

use offsite_cli::{run, Console, Ctx};
use offsite_core::runner::System;
use offsite_core::secrets::Keychain;
use offsite_core::store::Rustic;
use offsite_core::{Error, Home, Result};

struct Terminal;

impl Console for Terminal {
    fn out(&mut self, text: &str) {
        print!("{text}");
        let _ = std::io::stdout().flush();
    }
    fn err(&mut self, text: &str) {
        eprint!("{text}");
    }
    fn read_line(&mut self) -> String {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        line
    }
    fn ask_secret(&mut self, prompt: &str) -> Result<String> {
        rpassword::prompt_password(prompt).map_err(|err| Error::msg(format!("Could not read the password: {err}")))
    }
}

fn main() {
    let mut console = Terminal;
    let mut ctx = Ctx {
        home: Home::from_env(),
        runner: &System,
        secrets: &Keychain,
        store: &Rustic,
        #[cfg(feature = "phone")]
        phone: None,
        #[cfg(feature = "launchd")]
        agents_dir: offsite_core::schedule::default_agents_dir(),
        exe: std::env::current_exe().unwrap_or_else(|_| "offsite".into()),
        console: &mut console,
    };
    std::process::exit(run(std::env::args().collect(), &mut ctx));
}
