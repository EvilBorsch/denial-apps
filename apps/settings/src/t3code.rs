//! Local T3 Code (`EvilBorsch/t3code`) inspection, install/update, and harness
//! discovery for Denial Settings.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use denial_look::words::fill;
use serde_json::{Value, json};

pub const DEFAULT_REPO_URL: &str = "https://github.com/EvilBorsch/t3code.git";
pub const DEFAULT_BRANCH: &str = "main";
/// Распознаватель речи оболочки, пакет sber-whisper-asr.
const SPEECH_RECOGNIZER: &str = "/usr/bin/sber-whisper-asr";
const DEFAULT_PORT: u16 = 3773;
const PACKAGED_SHELL_DIR: &str = "/opt/T3 Code (Beta)";
const PACKAGED_SHELL_BIN: &str = "/opt/T3 Code (Beta)/t3code";
const PACKAGED_APP_ASAR: &str = "/opt/T3 Code (Beta)/resources/app.asar";
const HOT_BUNDLE_SCHEMA_VERSION: u64 = 1;
const HOT_BUNDLE_MANIFEST_ASSET: &str = "t3-hot-bundle.json";

/// Причины отказа: страница показывает их на языке приложения.
const BAD_MANIFEST: &str = "The T3 Code update manifest is not valid: {why}";
const NEWER_MANIFEST: &str = "This version of Settings does not know the T3 Code update format";
const MANIFEST_LACKS: &str = "The T3 Code update manifest has no {name}";
const NO_LAUNCHER: &str = "The T3 Code launcher is missing";
const NOT_STARTED: &str = "Could not start T3 Code: {why}";
const NOT_CREATED: &str = "Could not create {path}: {why}";
const NOT_WRITTEN: &str = "Could not write {path}: {why}";
const NOT_RUN: &str = "Could not run {program}: {why}";
const NOT_DOWNLOADED: &str = "Could not download {url}: {why}";
const WRONG_SUM: &str = "{file} is damaged: its SHA-256 is {actual}, not {expected}";
const NO_SUM: &str = "sha256sum gave no checksum";
const NOT_UNPACKED: &str = "Could not unpack the T3 Code update: {why}";
const INCOMPLETE_UPDATE: &str = "The T3 Code update has no desktop main.cjs or server bin.mjs";
const DPKG_FAILED: &str = "dpkg ended with {status}";

fn not_created(path: &Path, why: std::io::Error) -> String {
    fill(
        NOT_CREATED,
        &[
            ("path", &path.display().to_string()),
            ("why", &why.to_string()),
        ],
    )
}

fn not_written(path: &Path, why: std::io::Error) -> String {
    fill(
        NOT_WRITTEN,
        &[
            ("path", &path.display().to_string()),
            ("why", &why.to_string()),
        ],
    )
}

fn not_run(program: &str, why: std::io::Error) -> String {
    fill(NOT_RUN, &[("program", program), ("why", &why.to_string())])
}

fn not_downloaded(url: &str, why: &str) -> String {
    fill(NOT_DOWNLOADED, &[("url", url), ("why", why)])
}

fn wrong_sum(file: &str, expected: &str, actual: &str) -> String {
    fill(
        WRONG_SUM,
        &[("file", file), ("expected", expected), ("actual", actual)],
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ShellPackageInfo {
    version: String,
    commit: Option<String>,
    shell_abi_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HotBundleManifest {
    version: String,
    shell_abi_hash: String,
    asset_name: String,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveHotBundle {
    version: String,
    shell_abi_hash: String,
    bundle_dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    pub slug: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderInfo {
    pub instance_id: String,
    pub driver: String,
    pub display_name: String,
    pub enabled: bool,
    pub ready: bool,
    pub models: Vec<ModelInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub install_dir: PathBuf,
    pub installed: bool,
    pub commit: Option<String>,
    pub branch: Option<String>,
    pub server_running: bool,
    pub running_version: Option<String>,
    pub active_version: Option<String>,
    pub restart_needed: bool,
    pub speech_installed: bool,
    pub providers: Vec<ProviderInfo>,
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home/dmitry"))
}

pub fn resolve_install_dir(override_dir: Option<&str>) -> PathBuf {
    let raw = override_dir.unwrap_or("").trim();
    if raw.is_empty() {
        return home_dir().join(".local/share/t3code-evilborsch");
    }
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    PathBuf::from(raw)
}

pub fn probe(override_dir: Option<&str>) -> Status {
    let install_dir = resolve_install_dir(override_dir);
    let state_dir = if install_dir.join("state").is_dir() {
        install_dir.join("state")
    } else {
        home_dir().join(".t3")
    };

    let packaged = Path::new(PACKAGED_SHELL_BIN)
        .is_file()
        .then(|| read_asar_shell_info(Path::new(PACKAGED_APP_ASAR)))
        .flatten();

    let (installed, commit, branch, active_version) = if let Some(shell) = packaged {
        let active_hot = read_active_hot_bundle(&state_dir).filter(|hot| {
            hot.shell_abi_hash == shell.shell_abi_hash
                && compare_semver(&hot.version, &shell.version) == Ordering::Greater
                && hot.bundle_dir.join("apps/server/dist/bin.mjs").is_file()
                && hot
                    .bundle_dir
                    .join("apps/desktop/dist-electron/main.cjs")
                    .is_file()
        });
        let (label, active_ver) = match active_hot {
            Some(hot) => (format!("v{} (OTA)", hot.version), Some(hot.version)),
            None => (
                match shell.commit.as_deref() {
                    Some(c) => format!("v{} · {}", shell.version, &c[..c.len().min(7)]),
                    None => format!("v{}", shell.version),
                },
                Some(shell.version),
            ),
        };
        (true, Some(label), Some(DEFAULT_BRANCH.to_owned()), active_ver)
    } else {
        let server_bin = install_dir.join("app/apps/server/dist/bin.mjs");
        let app_dir = install_dir.join("app");
        let (commit, branch) = if app_dir.join(".git").exists() {
            (git_short_commit(&app_dir), git_branch(&app_dir))
        } else {
            (None, None)
        };
        (server_bin.is_file(), commit, branch, None)
    };

    let (port, running_version) = read_server_runtime(&state_dir);
    let server_running = tcp_open(port.unwrap_or(DEFAULT_PORT));
    let restart_needed = server_running
        && match (active_version.as_deref(), running_version.as_deref()) {
            (Some(active), Some(running)) => {
                compare_semver(active, running) == Ordering::Greater
            }
            _ => false,
        };
    let providers = read_providers(&state_dir);

    Status {
        install_dir,
        installed,
        commit,
        branch,
        server_running,
        running_version: server_running.then_some(running_version).flatten(),
        active_version,
        restart_needed,
        speech_installed: Path::new(SPEECH_RECOGNIZER).exists(),
        providers,
    }
}

fn read_server_runtime(state_dir: &Path) -> (Option<u16>, Option<String>) {
    let candidates = [
        state_dir.join("userdata/server-runtime.json"),
        state_dir.join("server-runtime.json"),
    ];
    for path in candidates {
        if let Ok(text) = fs::read_to_string(&path)
            && let Ok(val) = serde_json::from_str::<Value>(&text)
        {
            let port = val
                .get("port")
                .and_then(Value::as_u64)
                .and_then(|p| u16::try_from(p).ok());
            let version = val
                .get("serverVersion")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            return (port, version);
        }
    }
    (None, None)
}

/// Читает версию, коммит и `shellAbiHash` из заголовка Electron `app.asar`.
fn read_asar_shell_info(asar_path: &Path) -> Option<ShellPackageInfo> {
    let mut file = File::open(asar_path).ok()?;
    let mut prefix = [0u8; 16];
    file.read_exact(&mut prefix).ok()?;
    let json_size = u32::from_le_bytes(prefix[12..16].try_into().ok()?) as usize;
    if json_size == 0 || json_size > 16 * 1024 * 1024 {
        return None;
    }
    let mut header_bytes = vec![0u8; json_size];
    file.read_exact(&mut header_bytes).ok()?;
    let header: Value = serde_json::from_slice(&header_bytes).ok()?;
    let data_offset = 16u64 + ((json_size as u64 + 3) & !3);

    let pkg_bytes = read_asar_entry(&mut file, &header, data_offset, &["package.json"])?;
    let pkg: Value = serde_json::from_slice(&pkg_bytes).ok()?;
    let version = pkg.get("version").and_then(Value::as_str)?.trim().to_owned();
    let commit = pkg
        .get("t3codeCommitHash")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let boot_bytes = read_asar_entry(
        &mut file,
        &header,
        data_offset,
        &["apps", "desktop", "dist-electron", "boot.cjs"],
    )?;
    let boot_text = String::from_utf8_lossy(&boot_bytes);
    let shell_abi_hash = parse_shell_abi_hash_from_boot(&boot_text)?;

    Some(ShellPackageInfo {
        version,
        commit,
        shell_abi_hash,
    })
}

fn read_asar_entry(
    file: &mut File,
    header: &Value,
    data_offset: u64,
    segments: &[&str],
) -> Option<Vec<u8>> {
    let mut node = header;
    for segment in segments {
        node = node.get("files")?.get(*segment)?;
    }
    let size = node.get("size")?.as_u64()? as usize;
    let offset = node.get("offset")?.as_str()?.parse::<u64>().ok()?;
    if size > 4 * 1024 * 1024 {
        return None;
    }
    file.seek(SeekFrom::Start(data_offset.checked_add(offset)?))
        .ok()?;
    let mut buf = vec![0u8; size];
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn parse_shell_abi_hash_from_boot(boot_js: &str) -> Option<String> {
    let marker = "shellAbiHash = \"";
    let start = boot_js.find(marker)? + marker.len();
    let rest = &boot_js[start..];
    let end = rest.find('"')?;
    let hash = rest[..end].trim();
    (!hash.is_empty()).then(|| hash.to_owned())
}

fn read_active_hot_bundle(state_dir: &Path) -> Option<ActiveHotBundle> {
    let text = fs::read_to_string(state_dir.join("hot-bundles/active.json")).ok()?;
    parse_active_hot_bundle(&text)
}

fn parse_active_hot_bundle(text: &str) -> Option<ActiveHotBundle> {
    let val: Value = serde_json::from_str(text).ok()?;
    if val.get("schemaVersion").and_then(Value::as_u64) != Some(HOT_BUNDLE_SCHEMA_VERSION) {
        return None;
    }
    let version = val.get("version").and_then(Value::as_str)?.trim();
    let shell_abi_hash = val.get("shellAbiHash").and_then(Value::as_str)?.trim();
    let bundle_dir = val.get("bundleDir").and_then(Value::as_str)?.trim();
    if version.is_empty() || shell_abi_hash.is_empty() || bundle_dir.is_empty() {
        return None;
    }
    Some(ActiveHotBundle {
        version: version.to_owned(),
        shell_abi_hash: shell_abi_hash.to_owned(),
        bundle_dir: PathBuf::from(bundle_dir),
    })
}

fn parse_hot_bundle_manifest(text: &str) -> Result<HotBundleManifest, String> {
    let val: Value =
        serde_json::from_str(text).map_err(|e| fill(BAD_MANIFEST, &[("why", &e.to_string())]))?;
    if val.get("schemaVersion").and_then(Value::as_u64) != Some(HOT_BUNDLE_SCHEMA_VERSION) {
        return Err(NEWER_MANIFEST.to_owned());
    }
    let field = |name: &str| -> Result<String, String> {
        val.get(name)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| fill(MANIFEST_LACKS, &[("name", name)]))
    };
    Ok(HotBundleManifest {
        version: field("version")?,
        shell_abi_hash: field("shellAbiHash")?,
        asset_name: field("assetName")?,
        sha256: field("sha256")?.to_lowercase(),
    })
}

fn parse_github_repo(repo_url: &str) -> (String, String) {
    let trimmed = repo_url.trim().trim_end_matches('/').trim_end_matches(".git");
    if let Some(idx) = trimmed.find("github.com") {
        let rest = trimmed[idx + "github.com".len()..].trim_start_matches(['/', ':']);
        let mut parts = rest.split('/');
        if let (Some(owner), Some(repo)) = (parts.next(), parts.next())
            && !owner.is_empty()
            && !repo.is_empty()
        {
            return (owner.to_owned(), repo.to_owned());
        }
    }
    ("EvilBorsch".to_owned(), "t3code".to_owned())
}

fn compare_semver(a: &str, b: &str) -> Ordering {
    let parse = |s: &str| -> (Vec<u64>, Option<String>) {
        let clean = s.trim().trim_start_matches('v');
        let (core, pre) = match clean.split_once('-') {
            Some((c, p)) => (c, Some(p.to_owned())),
            None => (clean, None),
        };
        let nums = core
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect();
        (nums, pre)
    };
    let (an, ap) = parse(a);
    let (bn, bp) = parse(b);
    let len = an.len().max(bn.len());
    for i in 0..len {
        let av = an.get(i).copied().unwrap_or(0);
        let bv = bn.get(i).copied().unwrap_or(0);
        match av.cmp(&bv) {
            Ordering::Equal => {}
            ord => return ord,
        }
    }
    match (ap, bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => x.cmp(&y),
    }
}

fn tcp_open(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(220)).is_ok()
}

fn git_short_commit(app_dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["-C", &app_dir.to_string_lossy(), "rev-parse", "--short", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn git_branch(app_dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["-C", &app_dir.to_string_lossy(), "rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn read_providers(state_dir: &Path) -> Vec<ProviderInfo> {
    let mut by_id: BTreeMap<String, ProviderInfo> = BTreeMap::new();

    // 1. Read configured providerInstances from userdata/settings.json.
    let settings_path = state_dir.join("userdata/settings.json");
    if let Ok(text) = fs::read_to_string(&settings_path)
        && let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&text)
        && let Some(Value::Object(instances)) = root.get("providerInstances")
    {
        for (instance_id, raw) in instances {
            let Some(obj) = raw.as_object() else { continue };
            let driver = obj
                .get("driver")
                .and_then(Value::as_str)
                .unwrap_or(instance_id)
                .to_owned();
            let display_name = obj
                .get("displayName")
                .and_then(Value::as_str)
                .unwrap_or(instance_id)
                .to_owned();
            let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            by_id.insert(
                instance_id.clone(),
                ProviderInfo {
                    instance_id: instance_id.clone(),
                    driver,
                    display_name,
                    enabled,
                    ready: enabled,
                    models: Vec::new(),
                },
            );
        }
    }

    // 2. Enrich with cached provider snapshots in state/caches/*.json.
    let caches_dir = state_dir.join("caches");
    if let Ok(entries) = fs::read_dir(&caches_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if let Some(parsed) = parse_provider_cache(stem, &val) {
                let entry = by_id
                    .entry(parsed.instance_id.clone())
                    .or_insert_with(|| parsed.clone());
                if entry.models.is_empty() {
                    entry.models = parsed.models;
                }
                entry.ready = parsed.ready;
                if entry.display_name == entry.instance_id && !parsed.display_name.is_empty() {
                    entry.display_name = parsed.display_name;
                }
            }
        }
    }

    let mut list: Vec<ProviderInfo> = by_id.into_values().collect();
    // Show enabled/ready providers with models first.
    list.sort_by(|a, b| {
        b.ready
            .cmp(&a.ready)
            .then(b.enabled.cmp(&a.enabled))
            .then(b.models.len().cmp(&a.models.len()))
            .then(a.display_name.cmp(&b.display_name))
    });
    list
}

fn parse_provider_cache(stem: &str, value: &Value) -> Option<ProviderInfo> {
    let obj = value.as_object()?;
    let models_arr = obj.get("models").and_then(Value::as_array)?;
    let mut models = Vec::new();
    for m in models_arr {
        let Some(mo) = m.as_object() else { continue };
        let Some(slug) = mo.get("slug").and_then(Value::as_str) else {
            continue;
        };
        let name = mo
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(slug);
        let is_default = mo.get("isDefault").and_then(Value::as_bool).unwrap_or(false);
        models.push(ModelInfo {
            slug: slug.to_owned(),
            name: name.to_owned(),
            is_default,
        });
    }
    let display_name = obj
        .get("displayName")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(stem)
        .to_owned();
    let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let status = obj.get("status").and_then(Value::as_str).unwrap_or("");
    let ready = enabled && (status == "ready" || status == "warning");
    Some(ProviderInfo {
        instance_id: stem.to_owned(),
        driver: stem.to_owned(),
        display_name,
        enabled,
        ready,
        models,
    })
}

/// Launches the installed T3 Code desktop application detached.
pub fn launch(override_dir: Option<&str>) -> Result<(), String> {
    let install_dir = resolve_install_dir(override_dir);
    let launcher = install_dir.join("launch");
    let bin: PathBuf = if launcher.is_file() {
        launcher
    } else if Path::new(PACKAGED_SHELL_BIN).is_file() {
        PathBuf::from(PACKAGED_SHELL_BIN)
    } else {
        return Err(NO_LAUNCHER.to_owned());
    };
    Command::new(&bin)
        .arg("--ozone-platform=wayland")
        .env("ELECTRON_OZONE_PLATFORM_HINT", "auto")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| fill(NOT_STARTED, &[("why", &err.to_string())]))
}

/// Устанавливает или обновляет `EvilBorsch/t3code` через стабильный OTA-механизм
/// релизов: hot-bundle `t3-hot-bundle.json` при совпадении `shellAbiHash`, либо
/// `T3-Code-<version>-arm64.deb` при первом запуске или смене ABI оболочки.
pub fn install_or_update(
    override_dir: Option<&str>,
    repo_url: &str,
    _branch: &str,
) -> Result<String, String> {
    let install_dir = resolve_install_dir(override_dir);
    let state_dir = install_dir.join("state");
    for sub in ["state", "config", "data", "cache"] {
        let dir = install_dir.join(sub);
        fs::create_dir_all(&dir).map_err(|e| not_created(&dir, e))?;
    }

    let (owner, repo) = parse_github_repo(if repo_url.trim().is_empty() {
        DEFAULT_REPO_URL
    } else {
        repo_url
    });
    let manifest_url = format!(
        "https://github.com/{owner}/{repo}/releases/latest/download/{HOT_BUNDLE_MANIFEST_ASSET}"
    );
    let manifest_text = curl_text(&manifest_url)?;
    let manifest = parse_hot_bundle_manifest(&manifest_text)?;

    let packaged = Path::new(PACKAGED_SHELL_BIN)
        .is_file()
        .then(|| read_asar_shell_info(Path::new(PACKAGED_APP_ASAR)))
        .flatten();

    if let Some(shell) = packaged
        && shell.shell_abi_hash == manifest.shell_abi_hash
    {
        let current_version = read_active_hot_bundle(&state_dir)
            .filter(|hot| {
                hot.shell_abi_hash == shell.shell_abi_hash
                    && compare_semver(&hot.version, &shell.version) == Ordering::Greater
                    && hot.bundle_dir.join("apps/server/dist/bin.mjs").is_file()
            })
            .map(|hot| hot.version)
            .unwrap_or_else(|| shell.version.clone());

        write_packaged_launcher(&install_dir)?;
        if compare_semver(&manifest.version, &current_version) != Ordering::Greater {
            return Ok(fill(
                "v{version}, the latest",
                &[("version", &current_version)],
            ));
        }

        let archive_url = format!(
            "https://github.com/{owner}/{repo}/releases/download/v{}/{}",
            manifest.version, manifest.asset_name
        );
        let tmp_archive = std::env::temp_dir().join(format!(
            "t3-hot-bundle-{}-{}.tar.gz",
            manifest.version,
            std::process::id()
        ));
        curl_download(&archive_url, &tmp_archive)?;
        let actual_sha = sha256_file(&tmp_archive)?;
        if actual_sha != manifest.sha256 {
            let _ = fs::remove_file(&tmp_archive);
            return Err(wrong_sum(
                &manifest.asset_name,
                &manifest.sha256,
                &actual_sha,
            ));
        }

        let hot_root = state_dir.join("hot-bundles");
        let versions_dir = hot_root.join("versions");
        fs::create_dir_all(&versions_dir).map_err(|e| not_created(&versions_dir, e))?;
        let target_dir = versions_dir.join(&manifest.version);
        let staging_dir = versions_dir.join(format!(
            "{}.staging-{}",
            manifest.version,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&staging_dir);
        fs::create_dir_all(&staging_dir).map_err(|e| not_created(&staging_dir, e))?;

        let tar_out = Command::new("tar")
            .arg("-xzf")
            .arg(&tmp_archive)
            .arg("-C")
            .arg(&staging_dir)
            .output()
            .map_err(|e| not_run("tar", e))?;
        let _ = fs::remove_file(&tmp_archive);
        if !tar_out.status.success() {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(fill(
                NOT_UNPACKED,
                &[("why", String::from_utf8_lossy(&tar_out.stderr).trim())],
            ));
        }

        let main_cjs = staging_dir.join("apps/desktop/dist-electron/main.cjs");
        let server_mjs = staging_dir.join("apps/server/dist/bin.mjs");
        if !main_cjs.is_file() || !server_mjs.is_file() {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(INCOMPLETE_UPDATE.to_owned());
        }

        let _ = fs::remove_dir_all(&target_dir);
        fs::rename(&staging_dir, &target_dir).map_err(|e| not_written(&target_dir, e))?;

        let active_record = json!({
            "schemaVersion": HOT_BUNDLE_SCHEMA_VERSION,
            "version": manifest.version,
            "shellAbiHash": manifest.shell_abi_hash,
            "bundleDir": target_dir.to_string_lossy(),
        });
        let active_path = hot_root.join("active.json");
        let active_tmp = hot_root.join(format!("active.json.{}.tmp", std::process::id()));
        fs::write(&active_tmp, format!("{active_record:#}\n"))
            .map_err(|e| not_written(&active_tmp, e))?;
        fs::rename(&active_tmp, &active_path).map_err(|e| not_written(&active_path, e))?;
        let _ = fs::remove_file(hot_root.join("boot-attempt.json"));
        let _ = provision_hot_bundle_speech_modules(&hot_root);

        if let Ok(entries) = fs::read_dir(&versions_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name != manifest.version && name != current_version {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        let running_ver = read_server_runtime(&state_dir).1;
        if let Some(ref rv) = running_ver
            && tcp_open(read_server_runtime(&state_dir).0.unwrap_or(DEFAULT_PORT))
            && compare_semver(&manifest.version, rv) == Ordering::Greater
        {
            return Ok(fill(
                "v{version}, restart T3 Code to use it",
                &[("version", &manifest.version)],
            ));
        }
        return Ok(format!("v{} (OTA)", manifest.version));
    }

    // Первая установка либо обновление нативной оболочки (.deb arm64).
    // Hot-bundle-релизы (например v0.1.10018) часто не содержат .deb: ищем
    // самый свежий релиз с T3-Code-*-arm64.deb через GitHub Releases API.
    let (deb_version, deb_name, deb_url, sums_url) =
        resolve_latest_arm64_deb(&owner, &repo, &manifest.version)?;
    let tmp_deb = std::env::temp_dir().join(format!(
        "t3code-{}-{}.deb",
        deb_version,
        std::process::id()
    ));
    curl_download(&deb_url, &tmp_deb)?;
    if let Some(sums_url) = sums_url
        && let Ok(sums_text) = curl_text(&sums_url)
        && let Some(expected) = find_sha256_in_sums(&sums_text, &deb_name)
    {
        let actual = sha256_file(&tmp_deb)?;
        if actual != expected {
            let _ = fs::remove_file(&tmp_deb);
            return Err(wrong_sum(&deb_name, &expected, &actual));
        }
    }

    let install_out = Command::new("pkexec")
        .args(["dpkg", "-i"])
        .arg(&tmp_deb)
        .output()
        .map_err(|e| not_run("pkexec", e))?;
    let _ = fs::remove_file(&tmp_deb);
    if !install_out.status.success() {
        let stderr = String::from_utf8_lossy(&install_out.stderr);
        let tail: String = stderr
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(if tail.is_empty() {
            fill(DPKG_FAILED, &[("status", &install_out.status.to_string())])
        } else {
            tail
        });
    }

    let hot_root = state_dir.join("hot-bundles");
    let _ = fs::remove_file(hot_root.join("active.json"));
    let _ = fs::remove_file(hot_root.join("boot-attempt.json"));
    write_packaged_launcher(&install_dir)?;

    // Если поверх свежеустановленного .deb есть более новый hot-bundle с тем
    // же shellAbiHash — сразу накатываем и его.
    if compare_semver(&manifest.version, &deb_version) == Ordering::Greater
        && let Some(new_shell) = read_asar_shell_info(Path::new(PACKAGED_APP_ASAR))
        && new_shell.shell_abi_hash == manifest.shell_abi_hash
    {
        return install_or_update(override_dir, repo_url, _branch);
    }

    Ok(format!("v{} (.deb)", deb_version))
}

/// Находит новейший релиз `owner/repo`, содержащий `T3-Code-*-arm64.deb`.
fn resolve_latest_arm64_deb(
    owner: &str,
    repo: &str,
    fallback_version: &str,
) -> Result<(String, String, String, Option<String>), String> {
    let api_url = format!("https://api.github.com/repos/{owner}/{repo}/releases?per_page=15");
    if let Ok(body) = curl_text(&api_url)
        && let Ok(Value::Array(releases)) = serde_json::from_str::<Value>(&body)
    {
        for rel in releases {
            if rel.get("draft").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let Some(assets) = rel.get("assets").and_then(Value::as_array) else {
                continue;
            };
            let deb_asset = assets.iter().find(|a| {
                a.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.starts_with("T3-Code-") && n.ends_with("-arm64.deb"))
            });
            if let Some(asset) = deb_asset
                && let (Some(name), Some(url)) = (
                    asset.get("name").and_then(Value::as_str),
                    asset.get("browser_download_url").and_then(Value::as_str),
                )
            {
                let tag = rel
                    .get("tag_name")
                    .and_then(Value::as_str)
                    .unwrap_or(fallback_version)
                    .trim_start_matches('v')
                    .to_owned();
                let sums = assets.iter().find_map(|a| {
                    (a.get("name").and_then(Value::as_str) == Some("SHA256SUMS"))
                        .then(|| a.get("browser_download_url").and_then(Value::as_str))
                        .flatten()
                        .map(str::to_owned)
                });
                return Ok((tag, name.to_owned(), url.to_owned(), sums));
            }
        }
    }
    let deb_name = format!("T3-Code-{fallback_version}-arm64.deb");
    let deb_url = format!(
        "https://github.com/{owner}/{repo}/releases/download/v{fallback_version}/{deb_name}"
    );
    let sums_url = format!(
        "https://github.com/{owner}/{repo}/releases/download/v{fallback_version}/SHA256SUMS"
    );
    Ok((
        fallback_version.to_owned(),
        deb_name,
        deb_url,
        Some(sums_url),
    ))
}

/// Прокидывает `transcribe-cpp`, `koffi` и `@transcribe-cpp` из `app.asar` в
/// `hot-bundles/node_modules`, чтобы воркер GigaAM не падал с ERR_MODULE_NOT_FOUND.
fn provision_hot_bundle_speech_modules(hot_root: &Path) -> Result<(), String> {
    let dest_nm = hot_root.join("node_modules");
    if !Path::new(PACKAGED_APP_ASAR).is_file() {
        return Ok(());
    }
    let unpacked_nm = format!("{PACKAGED_SHELL_DIR}/resources/app.asar.unpacked/node_modules");
    let script = r#"
import json, os, sys
asar_path, unpacked_nm, dest_nm = sys.argv[1], sys.argv[2], sys.argv[3]
os.makedirs(dest_nm, exist_ok=True)
with open(asar_path, 'rb') as f:
    prefix = f.read(16)
    json_size = int.from_bytes(prefix[12:16], 'little')
    header = json.loads(f.read(json_size))
    data_offset = 16 + ((json_size + 3) & ~3)
    def extract(node, rel, out_path):
        if 'files' in node:
            os.makedirs(out_path, exist_ok=True)
            for k, v in node['files'].items():
                extract(v, rel + [k], os.path.join(out_path, k))
        elif node.get('unpacked'):
            src = os.path.join(unpacked_nm, *rel)
            if os.path.exists(src):
                if os.path.lexists(out_path): os.unlink(out_path)
                os.symlink(src, out_path)
        elif 'offset' in node and 'size' in node:
            f.seek(data_offset + int(node['offset']))
            os.makedirs(os.path.dirname(out_path), exist_ok=True)
            with open(out_path, 'wb') as wf:
                wf.write(f.read(int(node['size'])))
    nm = header.get('files', {}).get('node_modules', {}).get('files', {})
    for pkg in ('transcribe-cpp', 'koffi', '@transcribe-cpp'):
        if pkg in nm:
            extract(nm[pkg], [pkg], os.path.join(dest_nm, pkg))
"#;
    let out = Command::new("python3")
        .args(["-I", "-c", script, PACKAGED_APP_ASAR, &unpacked_nm])
        .arg(&dest_nm)
        .output()
        .map_err(|e| format!("Could not run python3 for speech modules: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(())
}

/// Мягко перезапускает T3 Code, чтобы активировать установленный OTA hot-bundle.
pub fn restart(override_dir: Option<&str>) -> Result<(), String> {
    let _ = Command::new("pkill")
        .args(["-TERM", "-f", PACKAGED_SHELL_BIN])
        .status();
    std::thread::sleep(Duration::from_millis(900));
    launch(override_dir)
}

fn curl_text(url: &str) -> Result<String, String> {
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "-H",
            "User-Agent: Denial-Settings/1.0",
            "--max-time",
            "20",
            url,
        ])
        .output()
        .map_err(|e| not_run("curl", e))?;
    if !out.status.success() {
        return Err(not_downloaded(
            url,
            String::from_utf8_lossy(&out.stderr).trim(),
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| not_downloaded(url, &e.to_string()))
}

fn curl_download(url: &str, dest: &Path) -> Result<(), String> {
    let out = Command::new("curl")
        .args(["-fsSL", "--max-time", "300", "-o"])
        .arg(dest)
        .arg(url)
        .output()
        .map_err(|e| not_run("curl", e))?;
    if !out.status.success() {
        let _ = fs::remove_file(dest);
        return Err(not_downloaded(
            url,
            String::from_utf8_lossy(&out.stderr).trim(),
        ));
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let out = Command::new("sha256sum")
        .arg(path)
        .output()
        .map_err(|e| not_run("sha256sum", e))?;
    if !out.status.success() {
        return Err(NO_SUM.to_owned());
    }
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| s.len() == 64)
        .ok_or_else(|| NO_SUM.to_owned())
}

fn find_sha256_in_sums(sums: &str, filename: &str) -> Option<String> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name == filename && hash.len() == 64 {
            return Some(hash.to_lowercase());
        }
    }
    None
}

fn write_packaged_launcher(install_dir: &Path) -> Result<(), String> {
    let launcher = install_dir.join("launch");
    let script = format!(
        r#"#!/bin/sh
set -eu
install_root=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
export T3CODE_HOME="$install_root/state"
export XDG_CONFIG_HOME="$install_root/config"
export XDG_DATA_HOME="$install_root/data"
export XDG_CACHE_HOME="$install_root/cache"
export T3CODE_DESKTOP_LAUNCHER_PATH="$install_root/launch"
if ! command -v codex >/dev/null 2>&1 && [ -x /usr/lib/chatgpt/resources/codex ]; then
    export PATH="$PATH:/usr/lib/chatgpt/resources"
fi
exec "{PACKAGED_SHELL_BIN}" --disable-setuid-sandbox "$@"
"#
    );
    fs::write(&launcher, script).map_err(|e| not_written(&launcher, e))?;
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755))
        .map_err(|e| not_written(&launcher, e))?;

    let apps_dir = home_dir().join(".local/share/applications");
    fs::create_dir_all(&apps_dir).map_err(|e| not_created(&apps_dir, e))?;
    let icon = if Path::new("/usr/share/icons/hicolor/512x512/apps/t3code.png").is_file() {
        "t3code".to_owned()
    } else {
        format!("{}/app/assets/prod/t3-black-web-icon-512x512.png", install_dir.display())
    };
    let desktop = format!(
        "[Desktop Entry]\n\
Type=Application\n\
Name=T3 Code (EvilBorsch)\n\
Comment=Control coding agents with T3 Code\n\
Exec=\"{}\" %U\n\
Icon={icon}\n\
StartupWMClass=com.t3tools.T3Code\n\
Terminal=false\n\
Categories=Development;\n",
        launcher.display()
    );
    let entry = apps_dir.join("com.t3tools.T3Code.desktop");
    fs::write(&entry, desktop).map_err(|e| not_written(&entry, e))?;
    let _ = PACKAGED_SHELL_DIR;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Страница подставляет причину в «Ошибка: {why}».
    #[test]
    fn its_own_reasons_read_in_each_language() {
        for why in [
            BAD_MANIFEST,
            NEWER_MANIFEST,
            MANIFEST_LACKS,
            NO_LAUNCHER,
            NOT_STARTED,
            NOT_CREATED,
            NOT_WRITTEN,
            NOT_RUN,
            NOT_DOWNLOADED,
            WRONG_SUM,
            NO_SUM,
            NOT_UNPACKED,
            INCOMPLETE_UPDATE,
            DPKG_FAILED,
        ] {
            for words in [crate::words::CHINESE, crate::words_ru::RUSSIAN] {
                assert!(words.iter().any(|(english, _)| *english == why), "{why}");
            }
        }
    }

    #[test]
    fn parses_provider_cache_snapshot() {
        let raw = json!({
            "displayName": "Antigravity",
            "enabled": true,
            "status": "ready",
            "models": [
                {"slug": "gemini-4-neon", "name": "Gemini 4 Neon", "isDefault": true},
                {"slug": "gemini-3-flash", "name": "Gemini 3 Flash", "isDefault": false}
            ]
        });
        let info = parse_provider_cache("antigravity", &raw).expect("cache parses");
        assert_eq!(info.instance_id, "antigravity");
        assert_eq!(info.display_name, "Antigravity");
        assert!(info.ready);
        assert_eq!(info.models.len(), 2);
        assert_eq!(info.models[0].slug, "gemini-4-neon");
        assert!(info.models[0].is_default);
    }

    #[test]
    fn parses_hot_bundle_manifest_and_compares_semver() {
        let manifest = parse_hot_bundle_manifest(
            r#"{
                "schemaVersion": 1,
                "version": "0.1.10012",
                "shellAbiHash": "b5cc7b1152981623",
                "assetName": "t3-hot-bundle-0.1.10012.tar.gz",
                "sha256": "E38B55E4914581B335C8BF3394C00630277FBFD309743AE3B890AC2E2062DB74"
            }"#,
        )
        .expect("manifest parses");
        assert_eq!(manifest.version, "0.1.10012");
        assert_eq!(manifest.shell_abi_hash, "b5cc7b1152981623");
        assert_eq!(
            manifest.sha256,
            "e38b55e4914581b335c8bf3394c00630277fbfd309743ae3b890ac2e2062db74"
        );
        assert_eq!(compare_semver("0.1.10013", "0.1.10012"), Ordering::Greater);
        assert_eq!(compare_semver("0.1.10012", "0.1.10012"), Ordering::Equal);
        assert_eq!(compare_semver("0.1.10012", "0.1.10012-beta.1"), Ordering::Greater);
        assert_eq!(
            parse_github_repo("https://github.com/EvilBorsch/t3code.git"),
            ("EvilBorsch".to_owned(), "t3code".to_owned())
        );
        assert_eq!(
            parse_shell_abi_hash_from_boot("const shellAbiHash = \"b5cc7b1152981623\";"),
            Some("b5cc7b1152981623".to_owned())
        );
    }
}
