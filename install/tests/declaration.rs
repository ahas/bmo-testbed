//! The install declaration (docs/install.md, 「The install declaration」).

use bmo_testbed_core::policy::install::INSTALL;
use bmo_testbed_install::declaration::{Encoding, InstallDeclaration, Read};

#[test]
fn a_declaration_reads_every_table() {
  let declaration = InstallDeclaration::parse(
    r#"
install = 1
restart = "true"
report = "http://127.0.0.1:{{port.a.web}}/"

[[needs]]
program = "git"
what = "git, from the system's packages"

[[port]]
name = "a.web"
number = 4100

[[token]]
name = "a.service"
file = "env/a.token"
encoding = "base64"

[[input]]
name = "a.bot"
what = "The bot's token"
file = "env/a-bot"
secret = true

[[value]]
name = "a.address"
value = "http://127.0.0.1:{{port.a.web}}"

[[database]]
name = "a"

[[settings]]
file = "env/a.toml"
text = "token = \"{{token.a.service}}\"\n"

[[line]]
file = "env/console.env"
key = "A_ADDRESS"
value = "{{value.a.address}}"

[[after]]
id = "first"
run = "true"
done = "false"
inputs = ["a.bot"]

[[verify]]
id = "hello"
run = "true"
what = "a message is read back"

[[skill]]
name = "a"
dir = "skills/a"
"#,
  )
  .unwrap();

  assert_eq!(declaration.token[0].encoding, Encoding::Base64);
  assert!(declaration.input[0].secret);
  assert_eq!(declaration.skill[0].dir, "skills/a");
  assert_eq!(declaration.names(), ["token.a.service", "port.a.web", "input.a.bot", "value.a.address"]);
}

#[test]
fn a_key_the_schema_does_not_name_is_refused() {
  assert!(
    InstallDeclaration::parse("install = 1\n[[port]]\nname = \"a\"\nnumber = 1\nhost = \"x\"\n").is_err()
  );
}

#[test]
fn another_major_is_refused() {
  assert!(InstallDeclaration::parse("install = 2\n").unwrap_err().contains("major"));
}

fn token_of(bytes: usize, encoding: &str) -> String {
  format!(
    "install = 1\n[[token]]\nname = \"a\"\nfile = \"env/a\"\nbytes = {bytes}\nencoding = \"{encoding}\"\n"
  )
}

#[test]
fn a_hexadecimal_token_declared_too_short_for_the_secret_shapes_is_refused() {
  let least = INSTALL.token.least_hex_bytes;
  let refused = InstallDeclaration::parse(&token_of(least - 1, "hex")).unwrap_err();

  assert!(refused.contains(&format!("at least {least}")), "{refused}");
  assert!(InstallDeclaration::parse(&token_of(least, "hex")).is_ok());
  assert!(InstallDeclaration::parse(&token_of(least - 1, "base64")).is_ok());
}

#[test]
fn the_shortest_hexadecimal_token_is_still_found_whole_by_the_secret_shapes() {
  let token = Encoding::Hex.text(&INSTALL.token.prefix, &vec![0; INSTALL.token.least_hex_bytes]);
  let redacted = bmo_secret_shapes::redact(&token, bmo_secret_shapes::MARKER);

  assert_eq!(redacted.text, bmo_secret_shapes::MARKER, "{token}");
}

#[test]
fn a_checkout_without_a_declaration_reads_as_missing() {
  let dir = tempfile::tempdir().unwrap();

  assert!(matches!(InstallDeclaration::read(dir.path()), Read::Missing));
}
