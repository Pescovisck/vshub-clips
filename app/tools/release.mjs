// What the Release workflow needs to know about a version, and the files it
// publishes. Only Node's own modules, so it runs anywhere:
//   node app/tools/release.mjs check             the version, once everything agrees on it
//   node app/tools/release.mjs notes             its changes, from CHANGELOG.md
//   node app/tools/release.mjs files <out dir>   the built installer and, when
//                                                updates are on, a checked latest.json
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const app = path.resolve(import.meta.dirname, "..");
const read = (f) => fs.readFileSync(path.join(app, f), "utf8").replaceAll("\r\n", "\n");
const conf = JSON.parse(read("tauri.conf.json"));
const { version } = conf;
const pubkey = conf.plugins.updater.pubkey.trim();

function fail(why) {
  console.error(`::error::${why}`);
  process.exit(1);
}

/** The version's section of the changelog, with its wrapped lines joined. */
function notes() {
  const [, body] = read("../CHANGELOG.md").split(/^## /m).slice(1)
    .map((s) => [s.split(/\s/, 1)[0], s.slice(s.indexOf("\n") + 1)])
    .find(([v]) => v === version) ?? [];
  const text = body?.trim().replace(/\n +(?=\S)/g, " ");
  return text || fail(`CHANGELOG.md has no changes listed for ${version}`);
}

function check() {
  const cargo = read("Cargo.toml").match(/^version = "(.+)"/m)?.[1];
  const lock = read("Cargo.lock").match(/^name = "vshub-clips"\nversion = "(.+)"/m)?.[1];
  if (cargo !== version || lock !== version) fail(`tauri.conf.json is ${version}, Cargo.toml ${cargo}, Cargo.lock ${lock}`);
  notes();
  return version;
}

/** Tauri's signature files are minisign's, in base64: a comment, then
 *  algorithm (2 bytes), key id (8) and the Ed25519 signature or key. */
const minisign = (b64) => {
  const lines = Buffer.from(b64, "base64").toString().split("\n");
  const raw = Buffer.from(lines[1], "base64");
  return { algorithm: raw.toString("latin1", 0, 2), id: raw.toString("hex", 2, 10), value: raw.subarray(10), comment: lines[2]?.replace("trusted comment: ", "") };
};

/** The same check installed apps make: a release they'd refuse isn't published. */
function verify(file, sig) {
  const key = minisign(pubkey), s = minisign(sig);
  if (key.id !== s.id) fail("the installer was signed with another key than the one in tauri.conf.json");
  const der = Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), key.value]);
  const hash = crypto.createHash("blake2b512").update(file).digest();
  if (s.algorithm !== "ED" || !crypto.verify(null, hash, crypto.createPublicKey({ key: der, format: "der", type: "spki" }), s.value)) fail("the installer's signature is wrong");
  if (!s.comment.split("\t").includes(`version:${version}`)) fail(`the installer isn't signed as ${version}`);
}

function files(out) {
  const dir = path.join(app, "target/release/bundle/nsis");
  const setup = path.join(dir, `${conf.productName}_${version}_x64-setup.exe`);
  // GitHub turns spaces in file names into dots; done here so the address in
  // latest.json is the real one.
  const name = path.basename(setup).replaceAll(" ", ".");
  fs.mkdirSync(out, { recursive: true });
  fs.copyFileSync(setup, path.join(out, name));
  if (!pubkey) return;
  const signature = fs.readFileSync(`${setup}.sig`, "utf8").trim();
  verify(fs.readFileSync(setup), signature);
  const [endpoint] = conf.plugins.updater.endpoints;
  const url = endpoint.replace("/latest/download/latest.json", `/download/v${version}/${name}`);
  const manifest = { version, notes: notes(), pub_date: new Date().toISOString(), platforms: { "windows-x86_64": { signature, url } } };
  fs.writeFileSync(path.join(out, "latest.json"), JSON.stringify(manifest, null, 2));
}

const [what, out] = process.argv.slice(2);
if (what === "check") console.log(check());
else if (what === "notes") console.log(notes());
else if (what === "files" && out) files(out);
else fail("usage: release.mjs check | notes | files <out dir>");
