//! Pure-Rust Steam transparent HTTPS data exporter (certs, hosts, UDP DNS, TLS MITM, AES+zlib).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, UdpSocket};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hidden_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use base64::Engine as _;
use chrono::Local;
use flate2::read::{GzDecoder, ZlibDecoder};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio_rustls::{TlsAcceptor, TlsConnector};

use crate::live_sync::apply_live_update as merge_live_update;

type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

const DEFAULT_AES_KEY: &[u8; 16] = b"Gr4S2eiNl7zq5MrU";
const ZERO_IV: &[u8; 16] = &[0u8; 16];
const HOSTS_PATH: &str = r"C:\Windows\System32\drivers\etc\hosts";
const MARKER_BEGIN: &str = "# >>> SW-TOOLKIT STEAM PROXY BEGIN >>>";
const MARKER_END: &str = "# <<< SW-TOOLKIT STEAM PROXY END <<<";
const CA_CN: &str = "SW-Toolkit Local Root CA";

pub const PROXIED_HOSTS: &[(&str, &str)] = &[
    ("summonerswar-eu-lb.qpyou.cn", "127.11.12.13"),
    ("summonerswar-gb-lb.qpyou.cn", "127.11.12.14"),
    ("summonerswar-sea-lb.qpyou.cn", "127.11.12.15"),
    ("summonerswar-jp-lb.qpyou.cn", "127.11.12.16"),
    ("summonerswar-kr-lb.qpyou.cn", "127.11.12.17"),
    ("summonerswar-cn-lb.qpyou.cn", "127.11.12.18"),
];

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticsReport {
    pub ok: bool,
    pub is_admin: bool,
    pub ca_trusted: bool,
    pub port_443_available: bool,
    pub hosts_clean: bool,
    pub fake_ip_detected: bool,
    pub dns_results: HashMap<String, Vec<String>>,
    pub issues: Vec<String>,
}

pub fn is_admin() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| {
        hidden_cmd("net")
            .args(["session"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    })
}

pub fn flush_dns() {
    let _ = hidden_cmd("ipconfig").args(["/flushdns"]).output();
}

pub fn is_ca_installed() -> bool {
    hidden_cmd("certutil")
        .args(["-store", "Root", CA_CN])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn ensure_certs(certs_dir: &Path) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    std::fs::create_dir_all(certs_dir).map_err(|e| e.to_string())?;
    let ca_crt = certs_dir.join("sw-toolkit-ca.crt");
    let leaf_crt = certs_dir.join("sw-toolkit-leaf.crt");
    let leaf_key = certs_dir.join("sw-toolkit-leaf.key");

    if ca_crt.exists() && leaf_crt.exists() && leaf_key.exists() {
        return Ok((ca_crt, leaf_crt, leaf_key));
    }

    // 1. Root CA
    let mut ca_params = CertificateParams::default();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, CA_CN);
    dn.push(DnType::OrganizationName, "SW-Toolkit");
    ca_params.distinguished_name = dn;

    let ca_kp = KeyPair::generate().map_err(|e| e.to_string())?;
    let ca_cert = ca_params.self_signed(&ca_kp).map_err(|e| e.to_string())?;

    // 2. Leaf SAN cert
    let mut leaf_params = CertificateParams::default();
    leaf_params.is_ca = IsCa::NoCa;
    leaf_params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let mut ldn = DistinguishedName::new();
    ldn.push(DnType::CommonName, "*.qpyou.cn");
    leaf_params.distinguished_name = ldn;
    let mut sans = vec![SanType::DnsName("*.qpyou.cn".try_into().unwrap())];
    for &(h, _) in PROXIED_HOSTS {
        sans.push(SanType::DnsName(h.try_into().unwrap()));
    }
    leaf_params.subject_alt_names = sans;

    let leaf_kp = KeyPair::generate().map_err(|e| e.to_string())?;
    let leaf_cert = leaf_params
        .signed_by(&leaf_kp, &ca_cert, &ca_kp)
        .map_err(|e| e.to_string())?;

    std::fs::write(&ca_crt, ca_cert.pem()).map_err(|e| e.to_string())?;
    let full_chain = format!("{}\n{}", leaf_cert.pem(), ca_cert.pem());
    std::fs::write(&leaf_crt, full_chain).map_err(|e| e.to_string())?;
    std::fs::write(&leaf_key, leaf_kp.serialize_pem()).map_err(|e| e.to_string())?;
    Ok((ca_crt, leaf_crt, leaf_key))
}

fn cert_install_command(ca_crt: &Path) -> Command {
    let mut command = hidden_cmd("powershell");
    command
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "Start-Process certutil -Verb RunAs -Wait -ArgumentList @('-addstore','-f','Root',$env:SW_TOOLKIT_CA_CERT)",
        ])
        .env("SW_TOOLKIT_CA_CERT", ca_crt);
    command
}

pub fn install_ca_windows(certs_dir: &Path) -> Result<String, String> {
    let (ca_crt, _, _) = ensure_certs(certs_dir)?;
    if is_admin() {
        let out = hidden_cmd("certutil")
            .args(["-addstore", "-f", "Root", &ca_crt.to_string_lossy()])
            .output()
            .map_err(|e| format!("调用 certutil 失败: {e}"))?;
        if out.status.success() {
            Ok("已将本地根证书安装到 Windows 受信任的根证书颁发机构！".to_string())
        } else {
            Err("certutil 安装证书失败，请确认已授予管理员权限。".to_string())
        }
    } else {
        // Auto-elevate certutil via UAC without interpolating the path into PowerShell source.
        let status = cert_install_command(&ca_crt)
            .status()
            .map_err(|e| format!("请求 UAC 失败: {e}"))?;
        if status.success() && is_ca_installed() {
            Ok("已通过管理员提权成功安装根证书！".to_string())
        } else {
            Err("未能安装根证书（可能取消了 UAC 授权）。".to_string())
        }
    }
}

pub fn find_qpyou_hosts() -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(HOSTS_PATH) else {
        return Vec::new();
    };
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#') && l.to_lowercase().contains("qpyou.cn"))
        .map(|l| l.to_string())
        .collect()
}

fn strip_qpyou_lines(content: &str) -> String {
    let mut out = Vec::new();
    let mut inside = false;
    for line in content.lines() {
        let s = line.trim();
        if s == MARKER_BEGIN {
            inside = true;
            continue;
        }
        if s == MARKER_END {
            inside = false;
            continue;
        }
        if inside {
            continue;
        }
        if !s.is_empty() && !s.starts_with('#') && s.to_lowercase().contains("qpyou.cn") {
            continue;
        }
        out.push(line);
    }
    while out.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        out.pop();
    }
    out.join("\n")
}

pub fn install_hosts() -> Result<(), String> {
    if !is_admin() {
        return Err(
            "修改 Windows hosts 需要管理员权限，请点击界面右上角「以管理员身份重启」按钮！"
                .to_string(),
        );
    }
    let orig = std::fs::read_to_string(HOSTS_PATH).unwrap_or_default();
    let base = strip_qpyou_lines(&orig);
    let mut block = vec![MARKER_BEGIN.to_string()];
    for &(host, ip) in PROXIED_HOSTS {
        block.push(format!("{ip}\t{host}"));
    }
    block.push(MARKER_END.to_string());
    let new_text = if base.is_empty() {
        format!("{}\n", block.join("\n"))
    } else {
        format!("{base}\n\n{}\n", block.join("\n"))
    };
    std::fs::write(HOSTS_PATH, new_text).map_err(|e| format!("写入 hosts 失败: {e}"))?;
    flush_dns();
    Ok(())
}

pub fn remove_hosts() -> Result<(), String> {
    if !is_admin() {
        return Err("清理 hosts 需要管理员权限！".to_string());
    }
    let orig = std::fs::read_to_string(HOSTS_PATH).unwrap_or_default();
    let cleaned = strip_qpyou_lines(&orig);
    let out = if cleaned.is_empty() {
        String::new()
    } else {
        format!("{cleaned}\n")
    };
    std::fs::write(HOSTS_PATH, out).map_err(|e| format!("还原 hosts 失败: {e}"))?;
    flush_dns();
    Ok(())
}

pub fn cleanup_stale_hosts_if_needed() -> bool {
    if !is_admin() || find_qpyou_hosts().is_empty() {
        return false;
    }
    remove_hosts().is_ok()
}

impl Drop for ExporterController {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Direct UDP DNS A-record query bypassing local Windows hosts file.
pub fn resolve_a_bypass_hosts(domain: &str) -> Vec<String> {
    let dns_servers = [
        "223.5.5.5:53",
        "119.29.29.29:53",
        "8.8.8.8:53",
        "1.1.1.1:53",
    ];
    let txid: u16 = 0x5A31;
    let mut query = Vec::with_capacity(64);
    query.extend_from_slice(&txid.to_be_bytes());
    query.extend_from_slice(&[0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    for part in domain.trim_matches('.').split('.') {
        query.push(part.len() as u8);
        query.extend_from_slice(part.as_bytes());
    }
    query.push(0);
    query.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]);

    for server in dns_servers {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
            continue;
        };
        let _ = sock.set_read_timeout(Some(Duration::from_millis(2000)));
        if sock.send_to(&query, server).is_err() {
            continue;
        }
        let mut buf = [0u8; 2048];
        let Ok((n, _)) = sock.recv_from(&mut buf) else {
            continue;
        };
        if n < 12 {
            continue;
        }
        let resp = &buf[..n];
        let r_txid = u16::from_be_bytes([resp[0], resp[1]]);
        if r_txid != txid {
            continue;
        }
        let qdcount = u16::from_be_bytes([resp[4], resp[5]]);
        let ancount = u16::from_be_bytes([resp[6], resp[7]]);
        let mut off = 12usize;
        for _ in 0..qdcount {
            off = skip_dns_name(resp, off) + 4;
        }
        let mut ips = Vec::new();
        for _ in 0..ancount {
            if off >= resp.len() {
                break;
            }
            off = skip_dns_name(resp, off);
            if off + 10 > resp.len() {
                break;
            }
            let rtype = u16::from_be_bytes([resp[off], resp[off + 1]]);
            let rclass = u16::from_be_bytes([resp[off + 2], resp[off + 3]]);
            let rdlen = u16::from_be_bytes([resp[off + 8], resp[off + 9]]) as usize;
            off += 10;
            if off + rdlen > resp.len() {
                break;
            }
            if rtype == 1 && rclass == 1 && rdlen == 4 {
                let ip = Ipv4Addr::new(resp[off], resp[off + 1], resp[off + 2], resp[off + 3]);
                ips.push(ip.to_string());
            }
            off += rdlen;
        }
        if !ips.is_empty() {
            return ips;
        }
    }
    Vec::new()
}

fn skip_dns_name(data: &[u8], mut off: usize) -> usize {
    while off < data.len() {
        let len = data[off];
        if len == 0 {
            return off + 1;
        }
        if (len & 0xC0) == 0xC0 {
            return off + 2;
        }
        off += 1 + len as usize;
    }
    off
}

pub fn run_diagnostics(running_exporter: bool) -> DiagnosticsReport {
    let admin = is_admin();
    let ca_trusted = is_ca_installed();
    let hosts_entries = find_qpyou_hosts();
    let hosts_clean = hosts_entries.is_empty() || running_exporter;
    let port_443_available =
        running_exporter || std::net::TcpListener::bind("127.11.12.13:443").is_ok();

    let mut dns_results = HashMap::new();
    for host in [
        "summonerswar-cn-lb.qpyou.cn",
        "summonerswar-gb-lb.qpyou.cn",
        "summonerswar-sea-lb.qpyou.cn",
    ] {
        dns_results.insert(host.to_string(), resolve_a_bypass_hosts(host));
    }
    let fake_ip_detected = dns_results
        .values()
        .flatten()
        .any(|ip| ip.starts_with("198.18.") || ip.starts_with("198.19."));

    let mut issues = Vec::new();
    if !admin {
        issues.push(
            "当前未以管理员身份运行：开启抓包修改 hosts 需要管理员权限（可点右上角一键提权重启）。"
                .to_string(),
        );
    }
    if !ca_trusted {
        issues.push("本地根证书尚未安装，点击「一键安装根证书」即可。".to_string());
    }
    if !port_443_available {
        issues.push("127.11.12.13:443 端口被占用，请关闭其他抓包工具或旧 SWEX。".to_string());
    }
    if !hosts_clean {
        issues.push("hosts 中检测到残留的 qpyou.cn 映射，可点击「清理 hosts」恢复。".to_string());
    }
    if fake_ip_detected {
        issues.push(
            "检测到 Fake-IP (198.18.x.x)，请在 Clash 中将 *.qpyou.cn 加入 fake-ip-filter。"
                .to_string(),
        );
    }

    DiagnosticsReport {
        ok: issues.is_empty(),
        is_admin: admin,
        ca_trusted,
        port_443_available,
        hosts_clean,
        fake_ip_detected,
        dns_results,
        issues,
    }
}

pub fn decrypt_response(b64_bytes: &[u8]) -> Result<Value, String> {
    let trimmed: Vec<u8> = b64_bytes
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let mut ct = base64::engine::general_purpose::STANDARD
        .decode(&trimmed)
        .map_err(|e| format!("base64 解码失败: {e}"))?;
    let pt = Aes128CbcDec::new(DEFAULT_AES_KEY.into(), ZERO_IV.into())
        .decrypt_padded_mut::<Pkcs7>(&mut ct)
        .map_err(|e| format!("AES-CBC 解密失败: {e}"))?;

    // Try zlib inflate first, fallback to raw JSON
    let mut z = ZlibDecoder::new(pt);
    let mut inflated = Vec::new();
    let json_bytes = if z.read_to_end(&mut inflated).is_ok() && !inflated.is_empty() {
        inflated
    } else {
        pt.to_vec()
    };
    serde_json::from_slice(&json_bytes).map_err(|e| format!("JSON 解析失败: {e}"))
}

fn create_temp_file(path: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if path.file_name().is_none() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "目标路径没有文件名",
        ));
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for _ in 0..128 {
        let sequence = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(
            ".sw-toolkit-{}-{}-{}.tmp",
            std::process::id(),
            nonce,
            sequence
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(file) => return Ok((temp, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "无法创建唯一的临时文件",
    ))
}

pub(crate) fn write_file_atomic(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let (temp, mut file) = create_temp_file(path)?;
    let result = (|| {
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn write_json_atomic(path: &Path, value: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| format!("序列化账号失败: {e}"))?;
    write_file_atomic(path, text.as_bytes()).map_err(|e| format!("保存账号文件失败: {e}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum BattleCaptureMode {
    Next,
    Continuous,
}

impl BattleCaptureMode {
    fn label(self) -> &'static str {
        match self {
            BattleCaptureMode::Next => "仅下一场",
            BattleCaptureMode::Continuous => "持续保存",
        }
    }
}

struct BattleCaptureState {
    mode: BattleCaptureMode,
    file: PathBuf,
    records: usize,
}

pub struct ExporterController {
    pub running: Arc<AtomicBool>,
    pub logs: Arc<Mutex<Vec<String>>>,
    stop_notify: Arc<Notify>,
    active_conns: Arc<AtomicUsize>,
    snapshot: Mutex<Option<Value>>,
    last_export_at: Mutex<Option<String>>,
    live_updates: AtomicUsize,
    battle_capture: Mutex<Option<BattleCaptureState>>,
    last_battle_capture_file: Mutex<Option<PathBuf>>,
}

impl ExporterController {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            logs: Arc::new(Mutex::new(Vec::new())),
            stop_notify: Arc::new(Notify::new()),
            active_conns: Arc::new(AtomicUsize::new(0)),
            snapshot: Mutex::new(None),
            last_export_at: Mutex::new(None),
            live_updates: AtomicUsize::new(0),
            battle_capture: Mutex::new(None),
            last_battle_capture_file: Mutex::new(None),
        }
    }

    pub fn load_snapshot(&self, data_dir: &Path) {
        let loaded = std::fs::read_to_string(data_dir.join("latest.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        if let Ok(mut guard) = self.snapshot.lock() {
            *guard = loaded;
        }
    }

    pub fn get_last_export_at(&self) -> Option<String> {
        self.last_export_at.lock().ok().and_then(|g| g.clone())
    }

    pub fn get_live_updates(&self) -> usize {
        self.live_updates.load(Ordering::SeqCst)
    }

    pub fn start_battle_capture(
        &self,
        data_dir: &Path,
        mode: BattleCaptureMode,
    ) -> Result<PathBuf, String> {
        let mut guard = self
            .battle_capture
            .lock()
            .map_err(|_| "战斗抓包状态锁不可用")?;
        if guard.is_some() {
            return Err("战斗报文保存已在运行，请先停止当前保存".to_string());
        }
        let dir = data_dir.join("battle_captures");
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建战斗报文目录失败: {e}"))?;
        let stamp = Local::now().format("%Y-%m-%d_%H-%M-%S%.3f");
        let suffix = match mode {
            BattleCaptureMode::Next => "next",
            BattleCaptureMode::Continuous => "continuous",
        };
        let file = dir.join(format!("battle_{stamp}_{suffix}.jsonl"));
        std::fs::write(&file, b"").map_err(|e| format!("创建战斗报文文件失败: {e}"))?;
        *guard = Some(BattleCaptureState {
            mode,
            file: file.clone(),
            records: 0,
        });
        self.push_log(format!(
            "开始保存战斗报文：{} ({})",
            file.display(),
            mode.label()
        ));
        Ok(file)
    }

    pub fn stop_battle_capture(&self) -> Option<PathBuf> {
        let state = self.battle_capture.lock().ok().and_then(|mut g| g.take());
        if let Some(state) = state {
            if let Ok(mut guard) = self.last_battle_capture_file.lock() {
                *guard = Some(state.file.clone());
            }
            self.push_log(format!(
                "已停止保存战斗报文：{} · 共 {} 条",
                state.file.display(),
                state.records
            ));
            Some(state.file)
        } else {
            None
        }
    }

    pub fn capture_battle_message(
        &self,
        hostname: &str,
        request: &Value,
        response: &Value,
    ) -> Result<bool, String> {
        let command = response
            .get("command")
            .and_then(Value::as_str)
            .or_else(|| request.get("command").and_then(Value::as_str))
            .unwrap_or("");
        if !command.starts_with("Battle") {
            return Ok(false);
        }

        let mut guard = self
            .battle_capture
            .lock()
            .map_err(|_| "战斗抓包状态锁不可用")?;
        let Some(state) = guard.as_mut() else {
            return Ok(false);
        };
        let record = json!({
            "captured_at": Local::now().to_rfc3339(),
            "hostname": hostname,
            "command": command,
            "request": request,
            "response": response,
        });
        let mut line =
            serde_json::to_string(&record).map_err(|e| format!("序列化战斗报文失败: {e}"))?;
        line.push('\n');
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&state.file)
            .map_err(|e| format!("打开战斗报文文件失败: {e}"))?;
        file.write_all(line.as_bytes())
            .map_err(|e| format!("写入战斗报文失败: {e}"))?;
        file.flush()
            .map_err(|e| format!("刷新战斗报文文件失败: {e}"))?;
        state.records += 1;

        if state.mode == BattleCaptureMode::Next && command.contains("Result") {
            let finished = guard.take();
            if let Some(finished) = finished {
                if let Ok(mut last) = self.last_battle_capture_file.lock() {
                    *last = Some(finished.file.clone());
                }
                self.push_log(format!(
                    "已完成下一场战斗报文保存：{} · 共 {} 条",
                    finished.file.display(),
                    finished.records
                ));
            }
        }
        Ok(true)
    }

    pub fn battle_capture_status(&self) -> Value {
        let active = self.battle_capture.lock().ok().and_then(|g| {
            g.as_ref().map(|state| {
                json!({
                    "active": true,
                    "mode": state.mode,
                    "mode_label": state.mode.label(),
                    "records": state.records,
                    "file": state.file,
                })
            })
        });
        let last_file = self
            .last_battle_capture_file
            .lock()
            .ok()
            .and_then(|g| g.clone());
        match active {
            Some(active) => active,
            None => json!({
                "active": false,
                "mode": null,
                "mode_label": null,
                "records": 0,
                "file": null,
                "last_file": last_file,
            }),
        }
    }

    pub fn store_login_snapshot(
        &self,
        data_dir: &Path,
        out_path: &Path,
        value: &Value,
    ) -> Result<(), String> {
        write_json_atomic(out_path, value)?;
        let mut guard = self
            .snapshot
            .lock()
            .map_err(|_| "账号快照锁不可用".to_string())?;
        write_json_atomic(&data_dir.join("latest.json"), value)?;
        *guard = Some(value.clone());
        self.live_updates.store(0, Ordering::SeqCst);
        self.mark_exported();
        Ok(())
    }

    pub fn apply_live_update(
        &self,
        data_dir: &Path,
        request: &Value,
        response: &Value,
    ) -> Option<Value> {
        let mut guard = self.snapshot.lock().ok()?;
        let snapshot = guard.as_mut()?;
        if !merge_live_update(snapshot, request, response) {
            return None;
        }
        let updated = snapshot.clone();
        write_json_atomic(&data_dir.join("latest.json"), &updated).ok()?;
        self.live_updates.fetch_add(1, Ordering::SeqCst);
        self.mark_exported();
        Some(updated)
    }

    pub fn flush_snapshot(&self, data_dir: &Path) -> Result<Option<Value>, String> {
        let guard = self
            .snapshot
            .lock()
            .map_err(|_| "账号快照锁不可用".to_string())?;
        let Some(snapshot) = guard.as_ref() else {
            return Ok(None);
        };
        write_json_atomic(&data_dir.join("latest.json"), snapshot)?;
        self.mark_exported();
        Ok(Some(snapshot.clone()))
    }

    fn mark_exported(&self) {
        if let Ok(mut guard) = self.last_export_at.lock() {
            *guard = Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
        }
    }

    pub fn push_log(&self, msg: impl Into<String>) {
        let line = format!("[{}] {}", Local::now().format("%H:%M:%S"), msg.into());
        if let Ok(mut g) = self.logs.lock() {
            g.push(line);
            if g.len() > 200 {
                let drain = g.len() - 200;
                g.drain(0..drain);
            }
        }
    }

    pub fn get_logs(&self) -> Vec<String> {
        self.logs.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn stop(&self) {
        if self.running.swap(false, Ordering::SeqCst) {
            self.stop_battle_capture();
            self.stop_notify.notify_waiters();
            if remove_hosts().is_ok() {
                self.push_log("已停止抓包代理并自动还原 Windows hosts 文件。");
            }
        } else if cleanup_stale_hosts_if_needed() {
            self.push_log("检测到残留 Windows hosts 跳转，已自动还原。");
        }
    }

    pub async fn start(
        self: &Arc<Self>,
        certs_dir: PathBuf,
        data_dir: PathBuf,
        on_export: Arc<dyn Fn(PathBuf, Value) + Send + Sync>,
    ) -> Result<(), String> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.load_snapshot(&data_dir);
        let (_, leaf_crt, leaf_key) = ensure_certs(&certs_dir)?;
        if !is_admin() {
            return Err("启动抓包需要管理员权限，请点击右上角「以管理员身份重启」！".to_string());
        }

        // Resolve real upstream IPs BEFORE touching hosts
        self.push_log("正在解析 6 大区服 Com2uS 网关真实公网 IP...");
        let mut upstreams = HashMap::new();
        for &(host, _) in PROXIED_HOSTS {
            let ips = resolve_a_bypass_hosts(host);
            if let Some(ip) = ips.first() {
                self.push_log(format!("  {host} -> {ip}"));
                upstreams.insert(host.to_string(), ip.clone());
            }
        }
        let upstreams = Arc::new(upstreams);

        // Load TLS server cert
        let certs: Vec<CertificateDer<'static>> = {
            let mut f =
                std::io::BufReader::new(std::fs::File::open(&leaf_crt).map_err(|e| e.to_string())?);
            rustls_pemfile::certs(&mut f)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("读取证书失败: {e}"))?
        };
        let key: PrivateKeyDer<'static> = {
            let mut f =
                std::io::BufReader::new(std::fs::File::open(&leaf_key).map_err(|e| e.to_string())?);
            rustls_pemfile::private_key(&mut f)
                .map_err(|e| format!("读取私钥失败: {e}"))?
                .ok_or_else(|| "私钥文件为空".to_string())?
        };
        let server_cfg = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .map_err(|e| format!("TLS 配置失败: {e}"))?;
        let acceptor = TlsAcceptor::from(Arc::new(server_cfg));

        // Upstream TLS client config
        let mut root_store = rustls::RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let client_cfg = rustls::ClientConfig::builder()
            .with_root_certificates(root_store)
            .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(client_cfg));

        install_hosts()?;
        self.running.store(true, Ordering::SeqCst);

        let mut listeners = Vec::new();
        for &(host, ip) in PROXIED_HOSTS {
            match TcpListener::bind(format!("{ip}:443")).await {
                Ok(l) => {
                    self.push_log(format!("监听就绪: {ip}:443 -> {host}"));
                    listeners.push((host.to_string(), l));
                }
                Err(e) => {
                    self.stop();
                    return Err(format!("绑定 {ip}:443 失败: {e}"));
                }
            }
        }

        self.push_log(
            "✅ Steam 抓包代理已全部启动！现在打开 Steam 启动《魔灵召唤》登录进岛即可自动导入...",
        );

        for (hostname, listener) in listeners {
            let ctrl = Arc::clone(self);
            let acceptor = acceptor.clone();
            let connector = connector.clone();
            let upstreams = Arc::clone(&upstreams);
            let data_dir = data_dir.clone();
            let on_export = Arc::clone(&on_export);

            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = ctrl.stop_notify.notified() => break,
                        res = listener.accept() => {
                            let Ok((stream, _)) = res else { break };
                            if !ctrl.running.load(Ordering::SeqCst) { break; }
                            let host = hostname.clone();
                            let acceptor = acceptor.clone();
                            let connector = connector.clone();
                            let upstreams = Arc::clone(&upstreams);
                            let data_dir = data_dir.clone();
                            let ctrl2 = Arc::clone(&ctrl);
                            let on_export2 = Arc::clone(&on_export);
                            tokio::spawn(async move {
                                handle_conn(host, stream, acceptor, connector, upstreams, data_dir, ctrl2, on_export2).await;
                            });
                        }
                    }
                }
            });
        }
        Ok(())
    }
}

async fn read_http_msg<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    is_response: bool,
) -> Option<(String, Vec<u8>, HashMap<String, String>, Vec<u8>)> {
    let mut raw_wire = Vec::with_capacity(4096);
    let start_line;
    let mut headers = HashMap::new();

    let mut line = Vec::new();
    let n = tokio::time::timeout(Duration::from_secs(30), reader.read_until(b'\n', &mut line))
        .await
        .ok()?
        .ok()?;
    if n == 0 {
        return None;
    }
    raw_wire.extend_from_slice(&line);
    start_line = String::from_utf8_lossy(&line).trim().to_string();

    loop {
        line.clear();
        let n = tokio::time::timeout(Duration::from_secs(30), reader.read_until(b'\n', &mut line))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        raw_wire.extend_from_slice(&line);
        if line == b"\r\n" || line == b"\n" {
            break;
        }
        if let Some(pos) = line.iter().position(|&b| b == b':') {
            let k = String::from_utf8_lossy(&line[..pos]).trim().to_lowercase();
            let v = String::from_utf8_lossy(&line[pos + 1..]).trim().to_string();
            headers.insert(k, v);
        }
    }

    if is_response {
        let code = start_line.split_whitespace().nth(1).unwrap_or("");
        if code == "204" || code == "304" {
            return Some((start_line, raw_wire, headers, Vec::new()));
        }
    }

    let te = headers
        .get("transfer-encoding")
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    if te.contains("chunked") {
        let mut body = Vec::new();
        loop {
            line.clear();
            let n = reader.read_until(b'\n', &mut line).await.ok()?;
            if n == 0 {
                break;
            }
            raw_wire.extend_from_slice(&line);
            let sz_str = String::from_utf8_lossy(&line);
            let sz_hex = sz_str.split(';').next().unwrap_or("0").trim();
            let sz = usize::from_str_radix(sz_hex, 16).ok()?;
            if sz == 0 {
                loop {
                    line.clear();
                    let m = reader.read_until(b'\n', &mut line).await.ok()?;
                    raw_wire.extend_from_slice(&line);
                    if m == 0 || line == b"\r\n" || line == b"\n" {
                        break;
                    }
                }
                break;
            }
            let mut chunk = vec![0u8; sz];
            reader.read_exact(&mut chunk).await.ok()?;
            let mut crlf = [0u8; 2];
            reader.read_exact(&mut crlf).await.ok()?;
            body.extend_from_slice(&chunk);
            raw_wire.extend_from_slice(&chunk);
            raw_wire.extend_from_slice(&crlf);
        }
        return Some((start_line, raw_wire, headers, body));
    }

    let cl: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if cl > 0 {
        let mut body = vec![0u8; cl];
        reader.read_exact(&mut body).await.ok()?;
        raw_wire.extend_from_slice(&body);
        return Some((start_line, raw_wire, headers, body));
    }

    if is_response
        && headers
            .get("connection")
            .map(|s| s.to_lowercase() == "close")
            .unwrap_or(false)
    {
        let mut body = Vec::new();
        let _ = reader.read_to_end(&mut body).await;
        raw_wire.extend_from_slice(&body);
        return Some((start_line, raw_wire, headers, body));
    }

    Some((start_line, raw_wire, headers, Vec::new()))
}

#[allow(clippy::too_many_arguments)]
async fn handle_conn(
    hostname: String,
    stream: TcpStream,
    acceptor: TlsAcceptor,
    connector: TlsConnector,
    upstreams: Arc<HashMap<String, String>>,
    data_dir: PathBuf,
    ctrl: Arc<ExporterController>,
    on_export: Arc<dyn Fn(PathBuf, Value) + Send + Sync>,
) {
    let cur = ctrl.active_conns.fetch_add(1, Ordering::SeqCst);
    if cur > 40 {
        ctrl.active_conns.fetch_sub(1, Ordering::SeqCst);
        ctrl.push_log("警告：检测到异常高并发，疑似代理回环，已自动拦截。");
        return;
    }

    let _guard = scopeguard_decrement(Arc::clone(&ctrl.active_conns));

    let Ok(client_tls) = acceptor.accept(stream).await else {
        return;
    };
    let Some(up_ip) = upstreams.get(&hostname) else {
        return;
    };
    let Ok(Ok(up_tcp)) = tokio::time::timeout(
        Duration::from_secs(10),
        TcpStream::connect(format!("{up_ip}:443")),
    )
    .await
    else {
        return;
    };
    let Ok(server_name) = ServerName::try_from(hostname.clone()) else {
        return;
    };
    let Ok(Ok(up_tls)) = tokio::time::timeout(
        Duration::from_secs(10),
        connector.connect(server_name, up_tcp),
    )
    .await
    else {
        return;
    };

    let (cr, mut cw) = tokio::io::split(client_tls);
    let (ur, mut uw) = tokio::io::split(up_tls);
    let mut c_reader = BufReader::with_capacity(256 * 1024, cr);
    let mut u_reader = BufReader::with_capacity(256 * 1024, ur);

    while let Some((req_start, req_wire, req_hdrs, req_body)) =
        read_http_msg(&mut c_reader, false).await
    {
        let req_path = req_start
            .split_whitespace()
            .nth(1)
            .unwrap_or("/")
            .to_string();
        if uw.write_all(&req_wire).await.is_err() || uw.flush().await.is_err() {
            break;
        }
        let Some((_, resp_wire, resp_hdrs, resp_body)) = read_http_msg(&mut u_reader, true).await
        else {
            break;
        };
        if cw.write_all(&resp_wire).await.is_err() || cw.flush().await.is_err() {
            break;
        }

        if req_path.contains("/api/gateway_c2.php") && !resp_body.is_empty() {
            let raw = if resp_hdrs
                .get("content-encoding")
                .map(|s| s.to_lowercase().contains("gzip"))
                .unwrap_or(false)
            {
                let mut gz = GzDecoder::new(&resp_body[..]);
                let mut dec = Vec::new();
                if gz.read_to_end(&mut dec).is_ok() {
                    dec
                } else {
                    resp_body
                }
            } else {
                resp_body
            };

            if let Ok(val) = decrypt_response(&raw) {
                let cmd = val
                    .get("command")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let request_value = decrypt_response(&req_body).unwrap_or(Value::Null);
                if cmd.starts_with("Battle") {
                    if let Err(e) = ctrl.capture_battle_message(&hostname, &request_value, &val) {
                        ctrl.push_log(format!("保存战斗报文失败: {e}"));
                    }
                }
                ctrl.push_log(format!("[{hostname}] 捕获 API 指令: {cmd}"));
                if cmd == "HubUserLogin" || cmd == "GuestLogin" {
                    let wname = val
                        .get("wizard_info")
                        .and_then(|w| w.get("wizard_name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("wizard");
                    let wid = val
                        .get("wizard_info")
                        .and_then(|w| w.get("wizard_id"))
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    let safe_name: String = wname
                        .chars()
                        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
                        .collect();
                    let _ = std::fs::create_dir_all(&data_dir);
                    let out_path = data_dir.join(format!("{safe_name}-{wid}.json"));
                    match ctrl.store_login_snapshot(&data_dir, &out_path, &val) {
                        Ok(()) => {
                            let m_cnt = val
                                .get("unit_list")
                                .and_then(|v| v.as_array())
                                .map(|a| a.len())
                                .unwrap_or(0);
                            ctrl.push_log(format!(
                                "🎉 导出成功！召唤师 {wname} (ID:{wid}) · {m_cnt} 只魔灵已自动加载到计算器！"
                            ));
                            on_export(out_path, val);
                        }
                        Err(e) => ctrl.push_log(format!("❌ 保存账号数据失败: {e}")),
                    }
                } else {
                    let is_full_shrine_cmd =
                        matches!(cmd.as_str(), "getUnitStorageList" | "GetWizardDataPart1");
                    let storage_val = if is_full_shrine_cmd {
                        val.get("unit_storage_list")
                            .or_else(|| val.pointer("/GetUnitStorageList/unit_storage_list"))
                            .cloned()
                    } else {
                        None
                    };
                    if let Some(storage) = storage_val.as_ref() {
                        let _ = std::fs::create_dir_all(&data_dir);
                        if let Ok(text) = serde_json::to_string_pretty(&val) {
                            let _ = std::fs::write(data_dir.join("shrine.json"), text);
                        }
                        let kinds = storage.as_array().map(|a| a.len()).unwrap_or(0);
                        let total_qty: i64 = storage
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|x| x.get("quantity").and_then(|q| q.as_i64()))
                                    .sum()
                            })
                            .unwrap_or(0);
                        if let Some(updated) =
                            ctrl.apply_live_update(&data_dir, &request_value, &val)
                        {
                            ctrl.push_log(format!(
                                "🎉 捕获到召唤封印所！共 {kinds} 种（总计 {total_qty} 只）魔灵，已自动合并到账号数据！"
                            ));
                            on_export(data_dir.join("latest.json"), updated);
                        } else {
                            ctrl.push_log(format!(
                                "捕获到召唤封印所！共 {kinds} 种（总计 {total_qty} 只）魔灵，已保存到 data/shrine.json。"
                            ));
                        }
                    } else {
                        if let Some(updated) =
                            ctrl.apply_live_update(&data_dir, &request_value, &val)
                        {
                            ctrl.push_log(format!("🔄 已同步游戏内最新变更: {cmd}"));
                            on_export(data_dir.join("latest.json"), updated);
                        }
                    }
                }
            }
        }

        let close_req = req_hdrs
            .get("connection")
            .map(|s| s.eq_ignore_ascii_case("close"))
            .unwrap_or(false);
        let close_resp = resp_hdrs
            .get("connection")
            .map(|s| s.eq_ignore_ascii_case("close"))
            .unwrap_or(false);
        if close_req || close_resp {
            break;
        }
    }
}

struct DecGuard(Arc<AtomicUsize>);
impl Drop for DecGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
fn scopeguard_decrement(a: Arc<AtomicUsize>) -> DecGuard {
    DecGuard(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cert_install_command_passes_certificate_path_through_environment() {
        let cert = Path::new(r"C:\Certs\odd '; Write-Host injected #\sw-toolkit-ca.crt");
        let command = cert_install_command(cert);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let script = args
            .windows(2)
            .find(|pair| pair[0] == "-Command")
            .map(|pair| pair[1].as_str())
            .unwrap();
        assert_eq!(
            script,
            "Start-Process certutil -Verb RunAs -Wait -ArgumentList @('-addstore','-f','Root',$env:SW_TOOLKIT_CA_CERT)"
        );
        assert!(!script.contains("Write-Host"));
        let value = command
            .get_envs()
            .find(|(key, _)| *key == "SW_TOOLKIT_CA_CERT")
            .and_then(|(_, value)| value)
            .unwrap();
        assert_eq!(value, cert.as_os_str());
    }

    #[test]
    fn atomic_json_write_supports_long_destination_filenames() {
        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!(
                "sw-desktop-atomic-long-name-test-{}",
                std::process::id()
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}.json", "a".repeat(240)));

        write_json_atomic(&path, &json!({"ok": true})).unwrap();

        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["ok"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn atomic_json_replacement_failure_preserves_destination_and_cleans_temp() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!(
                "sw-desktop-atomic-json-test-{}",
                std::process::id()
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("latest.json");
        std::fs::write(&path, br#"{"old":true}"#).unwrap();
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();

        let result = write_json_atomic(&path, &json!({"new": true}));

        assert!(result.is_err());
        drop(locked);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{"old":true}"#);
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != "latest.json")
            .count();
        assert_eq!(leftovers, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_updates_are_persisted_to_latest_json() {
        let dir = std::env::temp_dir().join(format!(
            "sw-desktop-live-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let latest = dir.join("latest.json");
        std::fs::write(
            &latest,
            br#"{"unit_list":[],"runes":[{"rune_id":1,"upgrade_curr":12}]}"#,
        )
        .unwrap();

        let controller = ExporterController::new();
        controller.load_snapshot(&dir);
        let request = json!({ "command": "UpgradeRune_v2", "rune_id": 1 });
        let response = json!({
            "command": "UpgradeRune_v2",
            "rune": { "rune_id": 1, "upgrade_curr": 15 }
        });

        let updated = controller
            .apply_live_update(&dir, &request, &response)
            .unwrap();
        assert_eq!(updated["runes"][0]["upgrade_curr"], 15);
        let disk: Value = serde_json::from_str(&std::fs::read_to_string(&latest).unwrap()).unwrap();
        assert_eq!(disk["runes"][0]["upgrade_curr"], 15);
        assert_eq!(controller.get_live_updates(), 1);
        assert!(controller.get_last_export_at().is_some());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn battle_capture_next_saves_one_battle_then_stops() {
        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("sw-battle-capture-next-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let controller = ExporterController::new();
        let file = controller
            .start_battle_capture(&dir, BattleCaptureMode::Next)
            .unwrap();
        controller
            .capture_battle_message(
                "summonerswar-cn-lb.qpyou.cn",
                &json!({ "command": "BattleDungeonStart", "battle_id": 1 }),
                &json!({ "command": "BattleDungeonStart", "battle_id": 1 }),
            )
            .unwrap();
        controller
            .capture_battle_message(
                "summonerswar-cn-lb.qpyou.cn",
                &json!({ "command": "BattleDungeonResult_V2", "battle_id": 1 }),
                &json!({ "command": "BattleDungeonResult_V2", "battle_id": 1, "win_lose": 1 }),
            )
            .unwrap();
        controller
            .capture_battle_message(
                "summonerswar-cn-lb.qpyou.cn",
                &json!({ "command": "BattleDungeonResult_V2", "battle_id": 2 }),
                &json!({ "command": "BattleDungeonResult_V2", "battle_id": 2, "win_lose": 1 }),
            )
            .unwrap();

        let text = std::fs::read_to_string(&file).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["command"], "BattleDungeonStart");
        assert_eq!(lines[1]["command"], "BattleDungeonResult_V2");
        assert_eq!(lines[1]["response"]["win_lose"], 1);
        let status = controller.battle_capture_status();
        assert_eq!(status["active"], false);
        assert_eq!(status["last_file"], file.to_string_lossy().as_ref());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn battle_capture_continuous_saves_until_stopped() {
        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!(
                "sw-battle-capture-continuous-{}",
                std::process::id()
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let controller = ExporterController::new();
        let file = controller
            .start_battle_capture(&dir, BattleCaptureMode::Continuous)
            .unwrap();
        for battle_id in 1..=2 {
            controller
                .capture_battle_message(
                    "summonerswar-cn-lb.qpyou.cn",
                    &json!({ "command": "BattleDungeonResult_V2", "battle_id": battle_id }),
                    &json!({ "command": "BattleDungeonResult_V2", "battle_id": battle_id, "win_lose": 1 }),
                )
                .unwrap();
        }
        assert_eq!(controller.battle_capture_status()["active"], true);
        assert_eq!(controller.battle_capture_status()["records"], 2);
        assert_eq!(controller.stop_battle_capture(), Some(file.clone()));
        controller
            .capture_battle_message(
                "summonerswar-cn-lb.qpyou.cn",
                &json!({ "command": "BattleDungeonResult_V2", "battle_id": 3 }),
                &json!({ "command": "BattleDungeonResult_V2", "battle_id": 3, "win_lose": 1 }),
            )
            .unwrap();

        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.lines().count(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn battle_capture_ignores_non_battle_commands() {
        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("sw-battle-capture-ignore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let controller = ExporterController::new();
        let file = controller
            .start_battle_capture(&dir, BattleCaptureMode::Continuous)
            .unwrap();
        let saved = controller
            .capture_battle_message(
                "summonerswar-cn-lb.qpyou.cn",
                &json!({ "command": "UpgradeRune_v2", "rune_id": 1 }),
                &json!({ "command": "UpgradeRune_v2", "rune_id": 1 }),
            )
            .unwrap();
        assert!(!saved);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        controller.stop_battle_capture();
        let _ = std::fs::remove_dir_all(dir);
    }
}
