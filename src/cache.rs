//! `potto run` のキャッシュ。
//!
//! 置き場所（`root`）は `$POTTO_CACHE_DIR`、なければ `$XDG_CACHE_HOME/potto`、なければ
//! `~/.cache/potto`。その下の `v{版}-{ランタイムの SHA-256 の先頭16桁}/`（`Cache::dir`）に置く。
//!
//! - ランタイムのファイル（`RUNTIME_FILES`）。g++ には `-I` でここを渡す。
//! - `potto.hpp.gch`：事前コンパイルしたヘッダー。プログラムと同じフラグで作る。作ったときの g++ の版と
//!   フラグの SHA-256 を `potto.hpp.gch.key` に書いておき、違えば作り直す（g++ を更新したときや
//!   `POTTO_RUN_OPT` を変えたとき。g++ は使えないヘッダーを黙って無視するので、そのままだと遅くなる）。
//! - `bin/{プログラムの C++・g++ のコマンド・フラグの SHA-256}`：実行ファイル。
//! - `tmp/`：書きかけのファイル。どれも `tmp/` に書いてから rename するので、同時に動いても壊れない。
//!
//! g++ の出力は利用者に見せない（集めるだけ）。g++ が失敗したら、`{root}/failed/{UNIX 時刻}/` に
//! `main.cpp`（生成した C++）と `g++.log`（コマンドと g++ の出力）を保存する。

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::driver::{RUNTIME_FILES, run_flags};

pub enum Error {
    /// g++ を起動できない。
    NoCompiler,
    /// g++ が失敗した。保存した C++ と g++ の出力のパス。
    CxxFailed { cpp: PathBuf, log: PathBuf },
    /// キャッシュに書けない。
    Io { path: PathBuf, error: io::Error },
}

/// キャッシュの置き場所。`HOME` もなければ None。空の環境変数は、ないものとして扱う。
pub fn root() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    var("POTTO_CACHE_DIR")
        .or_else(|| var("XDG_CACHE_HOME").map(|p| p.join("potto")))
        .or_else(|| var("HOME").map(|p| p.join(".cache").join("potto")))
}

/// 区切りが紛れないように、各部分の長さも入れた SHA-256（16進）。
fn sha256_hex<T: AsRef<[u8]>>(parts: &[T]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        let p = p.as_ref();
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// ランタイムのファイル（名前と中身）の SHA-256。
pub fn runtime_hash() -> String {
    let parts: Vec<&[u8]> = RUNTIME_FILES
        .iter()
        .flat_map(|(name, text)| [name.as_bytes(), text.as_bytes()])
        .collect();
    sha256_hex(&parts)
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |error| Error::Io {
        path: path.to_path_buf(),
        error,
    }
}

/// 書きかけのファイル。rename しないまま drop したら消す。
struct TempFile(PathBuf);

impl TempFile {
    fn persist(self, to: &Path) -> Result<(), Error> {
        std::fs::rename(&self.0, to).map_err(io_err(to))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub struct Cache {
    root: PathBuf,
    dir: PathBuf,
}

impl Cache {
    pub fn new(root: PathBuf) -> Cache {
        let dir = root.join(format!(
            "v{}-{}",
            env!("CARGO_PKG_VERSION"),
            &runtime_hash()[..16]
        ));
        Cache { root, dir }
    }

    /// `v{版}-{ランタイムの SHA-256 の先頭16桁}/`。
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// プログラム（Run の C++）の実行ファイル。キャッシュになければ（`use_bin_cache` が false なら
    /// いつも）コンパイルする。g++ は `cxx`、フラグは `run_flags(opt)` と `-I{dir}`。
    pub fn executable(
        &self,
        program: &str,
        cxx: &str,
        opt: u8,
        use_bin_cache: bool,
    ) -> Result<PathBuf, Error> {
        let mut flags: Vec<OsString> = run_flags(opt).into_iter().map(OsString::from).collect();
        let mut include = OsString::from("-I");
        include.push(&self.dir);
        flags.push(include);

        // g++ のコマンドも鍵に入れる（POTTO_CXX を変えたら、前の実行ファイルを使わない）。
        // g++ の版は入れない（調べるには g++ を起動するので、キャッシュにあるときも遅くなる）。
        let mut parts = vec![program.as_bytes(), cxx.as_bytes()];
        parts.extend(flags.iter().map(|f| f.as_encoded_bytes()));
        let exe = self.dir.join("bin").join(sha256_hex(&parts));
        if use_bin_cache && exe.is_file() {
            return Ok(exe);
        }
        self.prepare()?;
        self.ensure_pch(cxx, &flags, program)?;

        let cpp = self.temp_file(".cpp");
        std::fs::write(&cpp.0, program).map_err(io_err(&cpp.0))?;
        let out = self.temp_file("");
        let mut args = flags;
        args.extend([cpp.0.clone().into(), "-o".into(), out.0.clone().into()]);
        self.run_cxx(cxx, &args, program)?;
        out.persist(&exe)?;
        Ok(exe)
    }

    /// ディレクトリとランタイムのファイルを用意する。
    fn prepare(&self) -> Result<(), Error> {
        for d in [self.dir.join("bin"), self.dir.join("tmp")] {
            std::fs::create_dir_all(&d).map_err(io_err(&d))?;
        }
        for (name, text) in RUNTIME_FILES {
            let path = self.dir.join(name);
            if !path.is_file() {
                self.write_atomic(&path, text.as_bytes())?;
            }
        }
        Ok(())
    }

    /// `potto.hpp.gch` を、いまの g++ とフラグで作ったものにする。
    fn ensure_pch(&self, cxx: &str, flags: &[OsString], program: &str) -> Result<(), Error> {
        let mut parts = vec![cxx.as_bytes().to_vec(), compiler_version(cxx)?.into_bytes()];
        parts.extend(flags.iter().map(|f| f.as_encoded_bytes().to_vec()));
        let key = sha256_hex(&parts);
        let gch = self.dir.join("potto.hpp.gch");
        let key_path = self.dir.join("potto.hpp.gch.key");
        if gch.is_file() && std::fs::read_to_string(&key_path).is_ok_and(|k| k == key) {
            return Ok(());
        }
        let out = self.temp_file(".gch");
        let mut args = flags.to_vec();
        args.extend([
            "-x".into(),
            "c++-header".into(),
            self.dir.join("potto.hpp").into(),
            "-o".into(),
            out.0.clone().into(),
        ]);
        self.run_cxx(cxx, &args, program)?;
        out.persist(&gch)?;
        self.write_atomic(&key_path, key.as_bytes())
    }

    /// g++ を動かす。出力は集めるだけで見せない。失敗したら、program と g++ の出力を保存する。
    fn run_cxx(&self, cxx: &str, args: &[OsString], program: &str) -> Result<(), Error> {
        let out = Command::new(cxx)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|_| Error::NoCompiler)?;
        if out.status.success() {
            return Ok(());
        }
        let command: Vec<String> = std::iter::once(OsStr::new(cxx))
            .chain(args.iter().map(OsString::as_os_str))
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let log = format!(
            "$ {}\n{}\n{}{}",
            command.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let (cpp, log) = self.save_failure(program, &log)?;
        Err(Error::CxxFailed { cpp, log })
    }

    /// `{root}/failed/{UNIX 時刻}/` に main.cpp と g++.log を書く。同じ秒に2回失敗したら
    /// `{UNIX 時刻}-1` のように番号を足す。
    fn save_failure(&self, program: &str, log: &str) -> Result<(PathBuf, PathBuf), Error> {
        let base = self.root.join("failed");
        std::fs::create_dir_all(&base).map_err(io_err(&base))?;
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut n = 0;
        let dir = loop {
            let name = match n {
                0 => secs.to_string(),
                _ => format!("{secs}-{n}"),
            };
            let dir = base.join(name);
            match std::fs::create_dir(&dir) {
                Ok(()) => break dir,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
                Err(e) => return Err(io_err(&dir)(e)),
            }
        };
        let cpp = dir.join("main.cpp");
        let log_path = dir.join("g++.log");
        std::fs::write(&cpp, program).map_err(io_err(&cpp))?;
        std::fs::write(&log_path, log).map_err(io_err(&log_path))?;
        Ok((cpp, log_path))
    }

    /// `tmp/` の中の、ほかのプロセスとも重ならない名前。
    fn temp_file(&self, ext: &str) -> TempFile {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        TempFile(
            self.dir
                .join("tmp")
                .join(format!("{}-{nanos}-{n}{ext}", std::process::id())),
        )
    }

    /// `tmp/` に書いてから path に rename する。
    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> Result<(), Error> {
        let tmp = self.temp_file("");
        std::fs::write(&tmp.0, bytes).map_err(io_err(&tmp.0))?;
        tmp.persist(path)
    }
}

/// g++ の版（`--version` の1行目）。事前コンパイルしたヘッダーを作り直すかどうかに使う。
fn compiler_version(cxx: &str) -> Result<String, Error> {
    let out = Command::new(cxx)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .map_err(|_| Error::NoCompiler)?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().next().unwrap_or_default().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_separates_parts() {
        assert_ne!(sha256_hex(&["ab", "c"]), sha256_hex(&["a", "bc"]));
        assert_eq!(sha256_hex(&["x"]).len(), 64);
        assert_eq!(runtime_hash(), runtime_hash());
    }

    #[test]
    fn version_dir() {
        let c = Cache::new(PathBuf::from("/c"));
        let name = c.dir().file_name().unwrap().to_str().unwrap().to_string();
        assert_eq!(
            name,
            format!("v{}-{}", env!("CARGO_PKG_VERSION"), &runtime_hash()[..16])
        );
        assert_eq!(c.dir().parent(), Some(Path::new("/c")));
    }
}
