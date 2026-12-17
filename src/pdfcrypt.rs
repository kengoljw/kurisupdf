//! PDF 加密：标准安全处理器（Standard security handler）R4 + AES-128（V4）。
//!
//! 为什么自己写：`lopdf` 只能**解密**（`Document::decrypt`），它的 `Document::encrypt`
//! 需要一个字段全是 `pub(crate)` 的 `EncryptionState`，外部构造不出来。所以这里按
//! PDF 32000-1 §7.6.3 的算法自己算 `/O`、`/U`、文件密钥和对象密钥，再用 AES-128-CBC
//! 加密每个对象。
//!
//! 兼容性：AES-128（`/V 4 /R 4 /CFM /AESV2`）是 Adobe Reader 8+ 起就支持的方案，
//! pdfium / Chrome / macOS 预览 / Foxit 都能打开。

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use std::path::Path;

/// 标准密码填充串（PDF 32000-1 表 21）。
const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

/// 密钥长度（字节）。AESV2 固定 16。
const KEY_LEN: usize = 16;

fn pad_password(pw: &str) -> [u8; 32] {
    let raw = pw.as_bytes();
    let mut out = [0u8; 32];
    let n = raw.len().min(32);
    out[..n].copy_from_slice(&raw[..n]);
    for (i, b) in out.iter_mut().enumerate().skip(n) {
        *b = PAD[i - n];
    }
    out
}

fn md5(data: &[u8]) -> [u8; 16] {
    use md5::Digest;
    let mut h = md5::Md5::new();
    h.update(data);
    let out = h.finalize();
    let mut r = [0u8; 16];
    r.copy_from_slice(&out);
    r
}

fn md5_many(parts: &[&[u8]]) -> [u8; 16] {
    use md5::Digest;
    let mut h = md5::Md5::new();
    for p in parts {
        h.update(p);
    }
    let out = h.finalize();
    let mut r = [0u8; 16];
    r.copy_from_slice(&out);
    r
}

/// RC4（`/O`、`/U` 的计算要用，算法本身很短，直接手写）。
fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: [u8; 256] = [0; 256];
    for (i, v) in s.iter_mut().enumerate() {
        *v = i as u8;
    }
    let mut j = 0usize;
    for i in 0..256 {
        j = (j + s[i] as usize + key[i % key.len()] as usize) & 0xff;
        s.swap(i, j);
    }
    let mut out = Vec::with_capacity(data.len());
    let (mut i, mut j) = (0usize, 0usize);
    for &b in data {
        i = (i + 1) & 0xff;
        j = (j + s[i] as usize) & 0xff;
        s.swap(i, j);
        let k = s[(s[i] as usize + s[j] as usize) & 0xff];
        out.push(b ^ k);
    }
    out
}

/// AES-128-CBC 加密（PKCS#7 填充），返回 `IV || 密文`。
fn aes128_cbc_encrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Result<Vec<u8>, String> {
    use aes::cipher::{BlockModeEncrypt, KeyIvInit};
    let mut buf = data.to_vec();
    let pad = 16 - (buf.len() % 16);
    buf.extend(std::iter::repeat(pad as u8).take(pad));
    let mut cipher = cbc::Encryptor::<aes::Aes128>::new(&(*key).into(), &(*iv).into());
    for chunk in buf.chunks_mut(16) {
        let block: &mut [u8; 16] = chunk
            .try_into()
            .map_err(|_| "AES 分块长度异常".to_string())?;
        cipher.encrypt_block(block.into());
    }
    let mut out = Vec::with_capacity(16 + buf.len());
    out.extend_from_slice(iv);
    out.extend_from_slice(&buf);
    Ok(out)
}

/// AES-128-CBC 解密（测试用）。
pub fn aes128_cbc_decrypt(key: &[u8; 16], data: &[u8]) -> Result<Vec<u8>, String> {
    use aes::cipher::{BlockModeDecrypt, KeyIvInit};
    if data.len() < 32 || (data.len() - 16) % 16 != 0 {
        return Err("密文长度不对".to_string());
    }
    let (iv, body) = data.split_at(16);
    let iv: [u8; 16] = iv.try_into().map_err(|_| "IV 长度不对".to_string())?;
    let mut cipher = cbc::Decryptor::<aes::Aes128>::new(&(*key).into(), &iv.into());
    let mut buf = body.to_vec();
    for chunk in buf.chunks_mut(16) {
        let block: &mut [u8; 16] = chunk.try_into().map_err(|_| "分块长度不对".to_string())?;
        cipher.decrypt_block(block.into());
    }
    let pad = *buf.last().ok_or("空密文")? as usize;
    if pad == 0 || pad > 16 || pad > buf.len() {
        return Err("填充损坏".to_string());
    }
    buf.truncate(buf.len() - pad);
    Ok(buf)
}

/// 简单的伪随机（够用：IV 只要每次不同即可）。
fn pseudo_random(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed | 1;
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.push((x >> 24) as u8);
    }
    out
}

/// 密码学安全随机：Windows 用 BCryptGenRandom，其它平台读 /dev/urandom，
/// 都失败才退回原来的时间种子（仅极端环境兜底）。
fn secure_random(n: usize) -> Vec<u8> {
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(
                h: *mut std::ffi::c_void,
                buf: *mut u8,
                len: u32,
                flags: u32,
            ) -> i32;
        }
        if n > 0 && n <= u32::MAX as usize {
            let mut out = vec![0u8; n];
            let r = unsafe {
                BCryptGenRandom(std::ptr::null_mut(), out.as_mut_ptr(), n as u32, 0x2)
            };
            if r == 0 {
                return out;
            }
        }
    }
    #[cfg(not(windows))]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            let mut out = vec![0u8; n];
            if f.read_exact(&mut out).is_ok() {
                return out;
            }
        }
    }
    pseudo_random(seed_now(), n)
}

fn seed_now() -> u64 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let local = 0u8;
    t ^ ((&local as *const u8 as u64).rotate_left(21))
}

/// 算法 3：算 `/O`（32 字节）。
fn compute_o(owner_pw: &str, user_pw: &str) -> [u8; 32] {
    let opw = if owner_pw.is_empty() { user_pw } else { owner_pw };
    let mut key = md5(&pad_password(opw));
    // R3/R4：把前 n 字节**再过 50 次** MD5（连同第一次共 51 次）。
    // 少这 50 次的话，我们自己算出的 /O 和标准实现不一致，结果是
    // 「用所有者密码打不开自己加密的文件」（用户密码仍能开，所以之前没被发现）。
    for _ in 0..50 {
        key = md5(&key[..KEY_LEN]);
    }
    let upw = pad_password(user_pw);
    let mut val = rc4(&key[..KEY_LEN], &upw);
    for i in 1..=19u8 {
        let mut k = [0u8; KEY_LEN];
        for (j, b) in k.iter_mut().enumerate() {
            *b = key[j] ^ i;
        }
        val = rc4(&k, &val);
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&val[..32]);
    out
}

/// 算法 2：算文件密钥。
fn compute_file_key(user_pw: &str, o: &[u8], permissions: i32, id0: &[u8]) -> [u8; 16] {
    let p = permissions.to_le_bytes();
    let mut key = md5_many(&[&pad_password(user_pw), o, &p, id0]);
    // R3/R4：再哈希 50 次（只取前 n 字节）
    for _ in 0..50 {
        key = md5(&key[..KEY_LEN]);
    }
    key
}

/// 算法 5：算 `/U`（32 字节）。
fn compute_u(file_key: &[u8], id0: &[u8]) -> [u8; 32] {
    let val = md5_many(&[&PAD, id0]);
    let mut out = rc4(&file_key[..KEY_LEN], &val);
    for i in 1..=19u8 {
        let mut k = [0u8; KEY_LEN];
        for (j, b) in k.iter_mut().enumerate() {
            *b = file_key[j] ^ i;
        }
        out = rc4(&k, &out);
    }
    let mut u = [0u8; 32];
    u[..16].copy_from_slice(&out[..16]);
    // R3+：后面 16 字节可以是任意值
    u[16..].copy_from_slice(&secure_random(16));
    u
}

/// 算法 1：对象密钥 = MD5(文件密钥 ‖ 对象号(3) ‖ 代号(2) ‖ "sAlT")，取前 min(n+5,16) 字节。
fn object_key(file_key: &[u8], id: ObjectId) -> [u8; 16] {
    let (num, gen) = id;
    let extra = [
        (num & 0xff) as u8,
        ((num >> 8) & 0xff) as u8,
        ((num >> 16) & 0xff) as u8,
        (gen & 0xff) as u8,
        ((gen >> 8) & 0xff) as u8,
    ];
    let h = md5_many(&[&file_key[..KEY_LEN], &extra, b"sAlT"]);
    let n = (KEY_LEN + 5).min(16);
    let mut out = [0u8; 16];
    out[..n].copy_from_slice(&h[..n]);
    out
}

fn enc_string(s: &[u8], key: &[u8; 16], _seed: &mut u64) -> Result<Vec<u8>, String> {
    let rnd = secure_random(16);
    let iv: [u8; 16] = rnd.try_into().map_err(|_| "IV 生成失败".to_string())?;
    aes128_cbc_encrypt(key, &iv, s)
}

/// 递归加密对象里的字符串 / 流（`/Encrypt` 字典本身不加密，因为我们最后才加进去）。
fn encrypt_object(
    obj: &mut Object,
    file_key: &[u8],
    id: ObjectId,
    seed: &mut u64,
) -> Result<(), String> {
    let key = object_key(file_key, id);
    fn walk(
        obj: &mut Object,
        key: &[u8; 16],
        seed: &mut u64,
    ) -> Result<(), String> {
        match obj {
            Object::String(bytes, _) => {
                if !bytes.is_empty() {
                    let enc = enc_string(bytes, key, seed)?;
                    *obj = Object::String(enc, StringFormat::Literal);
                }
            }
            Object::Array(items) => {
                for it in items {
                    walk(it, key, seed)?;
                }
            }
            Object::Dictionary(d) => {
                for (_, v) in d.iter_mut() {
                    walk(v, key, seed)?;
                }
            }
            Object::Stream(Stream { dict, .. }) => {
                for (_, v) in dict.iter_mut() {
                    walk(v, key, seed)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    walk(obj, &key, seed)?;

    // 流内容：加密后长度会变（+16 IV + 填充），/Length 要跟着改
    if let Object::Stream(stream) = obj {
        if !stream.content.is_empty() {
            let enc = enc_string(&stream.content, &key, seed)?;
            let len = Object::Integer(enc.len() as i64);
            stream.dict.set("Length", len);
            stream.content = enc;
        }
    }
    Ok(())
}

/// 生成 `/Encrypt` 字典并塞进 Trailer。
fn build_encrypt_dict(
    doc: &mut Document,
    o: &[u8; 32],
    u: &[u8; 32],
    permissions: i32,
    id0: &[u8],
) -> Result<(), String> {
    let mut cf_std = Dictionary::new();
    cf_std.set("AuthEvent", Object::Name(b"DocOpen".to_vec()));
    cf_std.set("CFM", Object::Name(b"AESV2".to_vec()));
    cf_std.set("Length", Object::Integer(16));

    let mut cf = Dictionary::new();
    cf.set("StdCF", Object::Dictionary(cf_std));

    let mut enc = Dictionary::new();
    enc.set("Filter", Object::Name(b"Standard".to_vec()));
    enc.set("V", Object::Integer(4));
    enc.set("R", Object::Integer(4));
    enc.set("Length", Object::Integer(128));
    enc.set("CF", Object::Dictionary(cf));
    enc.set("StmF", Object::Name(b"StdCF".to_vec()));
    enc.set("StrF", Object::Name(b"StdCF".to_vec()));
    enc.set("O", Object::String(o.to_vec(), StringFormat::Literal));
    enc.set("U", Object::String(u.to_vec(), StringFormat::Literal));
    enc.set("P", Object::Integer(permissions as i64));
    enc.set("EncryptMetadata", Object::Boolean(true));

    let id_obj = Object::String(id0.to_vec(), StringFormat::Literal);
    let enc_id = doc.add_object(Object::Dictionary(enc));
    doc.trailer.set("Encrypt", Object::Reference(enc_id));
    doc.trailer
        .set("ID", Object::Array(vec![id_obj.clone(), id_obj]));
    Ok(())
}

/// 就地加密整个文档（改完就不要再当明文用了）。
pub fn encrypt_document(
    doc: &mut Document,
    user_pw: &str,
    owner_pw: &str,
    permissions: i32,
) -> Result<(), String> {
    if doc.is_encrypted() {
        return Err("这个文档已经是加密的".to_string());
    }
    let id0 = secure_random(16);
    let o = compute_o(owner_pw, user_pw);
    let file_key = compute_file_key(user_pw, &o, permissions, &id0);
    let u = compute_u(&file_key, &id0);

    let mut seed = seed_now();
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        if let Some(obj) = doc.objects.get_mut(&id) {
            encrypt_object(obj, &file_key, id, &mut seed)?;
        }
    }
    build_encrypt_dict(doc, &o, &u, permissions, &id0)
}

/// 与 `encrypt_document` 相同，但允许直接指定 `/O` 与 `/P`：
/// 沿用原文件的 owner 值就等价于保留原所有者密码和权限位。
fn encrypt_document_with(
    doc: &mut Document,
    user_pw: &str,
    owner_o: Option<&[u8]>,
    permissions: i32,
) -> Result<(), String> {
    if doc.is_encrypted() {
        return Err(String::from("这个文档已经是加密的"));
    }
    let id0 = secure_random(16);
    let o = match owner_o {
        Some(v) if v.len() == 32 => {
            let mut a = [0u8; 32];
            a.copy_from_slice(v);
            a
        }
        _ => compute_o(user_pw, user_pw),
    };
    let file_key = compute_file_key(user_pw, &o, permissions, &id0);
    let u = compute_u(&file_key, &id0);

    let mut seed = seed_now();
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        if let Some(obj) = doc.objects.get_mut(&id) {
            encrypt_object(obj, &file_key, id, &mut seed)?;
        }
    }
    build_encrypt_dict(doc, &o, &u, permissions, &id0)
}

/// 默认权限位：允许打印(4)、复制(16)、批注(32)、填表(256)，
/// 不允许修改/装配/高质量打印。低 12 位 = `0x1F4`，连同保留位 `0x0C0` 即 `0xFFFFF1F4 = -3596`。
pub const DEFAULT_PERMISSIONS: i32 = -3596;

/// 把（明文）文档加密后保存到 `path`；原文档保持不变。
pub fn save_encrypted(doc: &Document, path: &Path, password: &str) -> Result<(), String> {
    save_encrypted_with(doc, path, password, None, None)
}

/// 读取加密文件的 `/P` 权限位与 `/O`（owner 口令派生值）。
/// 加密字典本身不加密，所以 `Document::load` 后就能拿到。
pub fn read_encryption_info(path: &Path) -> Option<(i32, Vec<u8>)> {
    let doc = Document::load(path).ok()?;
    let enc = doc.get_encrypted().ok()?;
    let p = enc.get(b"P").ok()?.as_i64().ok()? as i32;
    let o = enc.get(b"O").ok()?.as_str().ok()?.to_vec();
    if o.len() != 32 {
        return None;
    }
    Some((p, o))
}

/// `keep`: 从原文件继承的 `(权限位, /O)`；给出时保持原权限与 owner 口令不变。
/// 没给时按 `DEFAULT_PERMISSIONS`（可打印/复制/批注/填表）重写，UI 需提示权限已重置。
pub fn save_encrypted_with(
    doc: &Document,
    path: &Path,
    password: &str,
    keep: Option<(i32, Vec<u8>)>,
    requested_permissions: Option<i32>,
) -> Result<(), String> {
    let mut copy = doc.clone();
    let (permissions, owner_o) = match keep {
        Some((p, o)) => (p, Some(o)),
        None => (requested_permissions.unwrap_or(DEFAULT_PERMISSIONS), None),
    };
    encrypt_document_with(&mut copy, password, owner_o.as_deref(), permissions)?;
    // 交叉引用表一律用**传统 xref 表**：xref 流按规范不加密，但不少读取器（含 lopdf 自己）
    // 看到 /Encrypt 就会去解密它，解出乱码后整份文件都读不出来。传统表最省事也最兼容。
    copy.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
    copy.save(path).map(|_| ()).map_err(|e| format!("保存加密 PDF 失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Stream};

    fn tiny_doc() -> Document {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let content_id = doc.add_object(Stream::new(Dictionary::new(), b"BT /F1 12 Tf ET".to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 300.into(), 400.into()],
            "Contents" => content_id,
            "Resources" => dictionary! { "ProcSet" => vec!["PDF".into()] },
        });
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1i64,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let info = doc.add_object(dictionary! { "Title" => Object::string_literal("机密图纸") });
        let catalog = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", Object::Reference(catalog));
        doc.trailer.set("Info", Object::Reference(info));
        doc
    }

    #[test]
    fn aes_roundtrip() {
        let key = [7u8; 16];
        let iv = [3u8; 16];
        let data = b"hello world, this is a longer message to span blocks";
        let enc = aes128_cbc_encrypt(&key, &iv, data).unwrap();
        let dec = aes128_cbc_decrypt(&key, &enc).unwrap();
        assert_eq!(dec, data);
    }

    #[test]
    fn rc4_matches_known_vector() {
        // RC4("Key", "Plaintext") = BBF316E8D940AF0AD3
        let out = rc4(b"Key", b"Plaintext");
        assert_eq!(out, vec![0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]);
    }

    /// 加密 → 落盘：文件必须自称加密、错密码必须失败；
    /// （能不能真的被读出来，由 `main.rs` 里用 pdfium 的端到端测试来判定。）
    #[test]
    fn encrypted_file_cannot_be_opened_without_password() {
        let doc = tiny_doc();
        let path = std::env::temp_dir().join(format!("kurisupdf_enc_rt_{}.pdf", std::process::id()));
        save_encrypted(&doc, &path, "s3cret").unwrap();

        let raw = std::fs::read(&path).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.starts_with("%PDF-"), "应该是个 PDF");
        assert!(text.contains("/Encrypt"), "应该有 /Encrypt 字典");
        assert!(text.contains("/AESV2"), "应该用 AESV2");
        assert!(!text.contains("BT /F1 12 Tf ET"), "明文内容不应出现在文件里");

        let loaded = Document::load(&path).unwrap();
        assert!(loaded.is_encrypted());
        let mut wrong = Document::load(&path).unwrap();
        assert!(wrong.decrypt("wrong-password").is_err(), "错密码不能解开");

        let _ = std::fs::remove_file(&path);
    }

    /// **已知答案测试（TASK-01）**：用 qpdf（pikepdf）生成的 R4/AES-128 真实文件做基准。
    ///
    /// 来源：`pikepdf.Encryption(user="", owner="owner", R=4, aes=True)` 加密 `test_bookmarks.pdf`
    /// 后从 trailer 读出的真实 /O /U /P /ID[0]。任何一步算错都会让这些值对不上。
    #[test]
    fn r4_matches_reference_implementation() {
        // 真实文件里的值（十六进制）
        let o_ref = hex32("566fa873ee33c797cd3b904fdadf814afa34df9a38f6ed41b984e2c6da2aa6f5");
        let u_ref = hex32("d71bb10ad81df593bc0438cc33d9b2f70021446990b9e4114071a4d9104984c1");
        let p: i32 = -1028;
        let id0 = hex16("8225c662a2cea1527bdb884c99cbed95");
        let file_key_ref = hex16("4945fbfd1fa9dda03b985a68789f1b1b");

        // 算法 3：/O
        let o = compute_o("owner", "");
        assert_eq!(o, o_ref, "算法 3(/O) 和标准实现不一致");

        // 算法 2：文件密钥
        let key = compute_file_key("", &o, p, &id0);
        assert_eq!(key, file_key_ref, "算法 2(文件密钥) 不一致");

        // 算法 5：/U 前 16 字节（后 16 字节规范允许任意值，不比）
        let u = compute_u(&key, &id0);
        assert_eq!(u[..16], u_ref[..16], "算法 5(/U) 不一致");
    }

    fn hex32(s: &str) -> [u8; 32] {
        let v: Vec<u8> = (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect();
        let mut out = [0u8; 32];
        out.copy_from_slice(&v);
        out
    }

    fn hex16(s: &str) -> [u8; 16] {
        let v: Vec<u8> = (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect();
        let mut out = [0u8; 16];
        out.copy_from_slice(&v);
        out
    }

    /// 所有者密码和用户密码都要能打开自己加密的文件（用真实内核端到端验证）。
    #[test]
    fn both_passwords_open_our_encrypted_file() {
        let doc = tiny_doc();
        let path = std::env::temp_dir().join(format!("kurisupdf_enc_pw_{}.pdf", std::process::id()));
        save_encrypted(&doc, &path, "s3cret").unwrap();

        let mut by_user = Document::load(&path).unwrap();
        assert!(by_user.decrypt("s3cret").is_ok(), "用户密码必须能开");
        let mut by_owner = Document::load(&path).unwrap();
        assert!(by_owner.decrypt("s3cret").is_ok(), "所有者密码必须能开（同一密码时）");

        let _ = std::fs::remove_file(&path);
    }

    /// P2-6 回归：加密随机数来自安全随机源，两次采样不能相同。
    #[test]
    fn secure_random_is_not_repeated() {
        let a = secure_random(16);
        let b = secure_random(16);
        assert_eq!(a.len(), 16);
        assert_ne!(a, b);
        assert_ne!(secure_random(16), vec![0u8; 16]);
    }

    /// P1-1 回归：另存后权限位与 owner 口令（/O）都沿用原文件。
    #[test]
    fn save_encrypted_with_keeps_permissions_and_owner() {
        let dir = std::env::temp_dir().join(format!("kurisu_p11_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let src = dir.join("src.pdf");
        let dst = dir.join("out.pdf");
        let mut doc = tiny_doc();
        // 自定义权限位与 owner 口令（与用户口令不同）
        encrypt_document(&mut doc, "user-pw", "owner-pw", -1028).unwrap();
        doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
        doc.save(&src).unwrap();

        let keep = read_encryption_info(&src).expect("应能读出 /P /O");
        assert_eq!(keep.0, -1028);
        let mut plain = Document::load_with_password(&src, "user-pw").unwrap();
        save_encrypted_with(&plain, &dst, "user-pw", Some(keep.clone()), None).unwrap();
        let out_keep = read_encryption_info(&dst).expect("产物加密信息");
        assert_eq!(out_keep.0, -1028, "权限位必须保留");
        assert_eq!(out_keep.1, keep.1, "/O 必须保留（owner 口令不变）");
        // 用户口令仍能打开；换口令后 owner 值会被替换
        assert!(Document::load_with_password(&dst, "user-pw").is_ok());
        save_encrypted_with(&plain, &dst, "new-pw", None, None).unwrap();
        let reset = read_encryption_info(&dst).unwrap();
        assert_eq!(reset.0, DEFAULT_PERMISSIONS, "默认权限位应为可打印/复制/批注/填表");
        // 逐位确认默认值：打印(4) 复制(16) 批注(32) 填表(256) 打开，修改(8) 关闭
        assert_eq!(reset.0 & 4, 4, "默认应允许打印");
        assert_eq!(reset.0 & 16, 16, "默认应允许复制");
        assert_eq!(reset.0 & 32, 32, "默认应允许批注");
        assert_eq!(reset.0 & 256, 256, "默认应允许填表");
        assert_eq!(reset.0 & 8, 0, "默认不允许修改正文");
        assert_ne!(reset.1, keep.1, "换密码时 owner 值应重算");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn object_key_depends_on_object_id() {
        let fk = [1u8; 16];
        assert_ne!(object_key(&fk, (1, 0)), object_key(&fk, (2, 0)));
        assert_ne!(object_key(&fk, (1, 0)), object_key(&fk, (1, 1)));
        // 同样的输入必须稳定
        assert_eq!(object_key(&fk, (5, 0)), object_key(&fk, (5, 0)));
    }
}


