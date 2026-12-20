//! Shell discovery and startup. ConPTY gets an absolute executable path and
//! fixed arguments. Neither the user's directory nor their input becomes code.
use super::local;
use std::{
    env,
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Bash,
    PowerShell,
    WindowsPowerShell,
}

impl ShellKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bash => "Git Bash",
            Self::PowerShell => "PowerShell 7",
            Self::WindowsPowerShell => "Windows PowerShell 5.1",
        }
    }

    pub fn installed() -> &'static [(Self, PathBuf)] {
        static SHELLS: OnceLock<Vec<(ShellKind, PathBuf)>> = OnceLock::new();
        SHELLS.get_or_init(|| {
            let at =
                |key, relative: &str| env::var_os(key).map(|p| PathBuf::from(p).join(relative));
            let mut available = Vec::new();
            if let Some(path) = [
                at("ProgramFiles", r"Git\usr\bin\bash.exe"),
                at("LOCALAPPDATA", r"Programs\Git\usr\bin\bash.exe"),
            ]
            .into_iter()
            .flatten()
            .find(|p| local(p) && p.is_file())
            {
                available.push((Self::Bash, path));
            }
            // Never search the process working directory or a relative PATH entry.
            let search = env::var_os("PATH").unwrap_or_default();
            if let Some(path) = at("ProgramFiles", r"PowerShell\7\pwsh.exe")
                .into_iter()
                .chain(env::split_paths(&search).map(|dir| dir.join("pwsh.exe")))
                .find(|p| local(p) && p.is_file())
            {
                available.push((Self::PowerShell, path));
            }
            if let Some(path) = at(
                "SystemRoot",
                r"System32\WindowsPowerShell\v1.0\powershell.exe",
            )
            .filter(|p| local(p) && p.is_file())
            {
                available.push((Self::WindowsPowerShell, path));
            }
            available
        })
    }

    pub fn preferred() -> Self {
        Self::installed()
            .first()
            .map_or(Self::Bash, |(kind, _)| *kind)
    }

    pub(super) fn executable(self) -> io::Result<&'static Path> {
        Self::installed()
            .iter()
            .find_map(|(shell, exe)| (*shell == self).then_some(exe.as_path()))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("未找到 {}，请安装受支持的终端", self.label()),
                )
            })
    }

    pub(super) fn arguments(self, reports: &Path) -> io::Result<OsString> {
        if self == Self::Bash {
            let init = reports.join("init");
            let init = init
                .to_str()
                .ok_or_else(|| io::Error::other("无法转换启动脚本路径"))?;
            return Ok(OsString::from(format!(
                "--noprofile --rcfile \"{}\" -i",
                init.replace('\\', "/")
            )));
        }
        Ok(OsString::from(format!(
            "-NoLogo -NoProfile -NoExit -Command \"{}\"",
            POWERSHELL_INIT.replace(['\n', '\r'], " ")
        )))
    }

    pub(super) fn environment(self, reports: &Path, cwd: &Path) -> Vec<u16> {
        let mut variables: Vec<_> = env::vars_os()
            .filter(|(name, _)| {
                let key = name.to_string_lossy().to_ascii_uppercase();
                if matches!(
                    key.as_str(),
                    "TERM" | "ATLAS_GPUI_REPORT" | "ATLAS_GPUI_CWD"
                ) {
                    return false;
                }
                self != Self::Bash
                    || (!key.starts_with("BASH_FUNC_")
                        && !matches!(
                            key.as_str(),
                            "BASH_ENV"
                                | "ENV"
                                | "HISTFILE"
                                | "PROMPT_COMMAND"
                                | "INPUTRC"
                                | "LANG"
                                | "LC_ALL"
                                | "SHELLOPTS"
                                | "BASHOPTS"
                                | "CDPATH"
                                | "PS1"
                                | "PS4"
                        ))
            })
            .collect();
        variables.push(("TERM".into(), "xterm-256color".into()));
        if self == Self::Bash {
            for (name, value) in [
                ("BASH_ENV", "/dev/null"),
                ("HISTFILE", "/dev/null"),
                ("INPUTRC", "/dev/null"),
                ("LANG", "C.UTF-8"),
                ("LC_ALL", "C.UTF-8"),
            ] {
                variables.push((name.into(), value.into()));
            }
        } else {
            variables.push(("ATLAS_GPUI_CWD".into(), cwd.as_os_str().to_owned()));
            variables.push(("ATLAS_GPUI_REPORT".into(), reports.as_os_str().to_owned()));
        }
        variables.sort_by_cached_key(|(key, _)| key.to_string_lossy().to_uppercase());
        let mut result = Vec::new();
        for (mut name, value) in variables {
            name.push("=");
            name.push(value);
            result.extend(super::win::wide(&name));
        }
        result.push(0);
        result
    }
}

// UTF-8 without BOM on both engines. The unique report path travels in the
// environment, so even quote characters in the temp directory are literal.
// Non-filesystem providers report an empty path and cannot change the browser.
const POWERSHELL_INIT: &str = r#"
    try { Set-Location -LiteralPath $env:ATLAS_GPUI_CWD -ErrorAction Stop } catch { exit 1 };
    $env:ATLAS_GPUI_CWD = $null;
    $global:__atlas_prompt = [IO.Path]::Combine($env:ATLAS_GPUI_REPORT,'prompt');
    $global:__atlas_seq = 0;
    $env:ATLAS_GPUI_REPORT = $null;
    if (Get-Module PSReadLine) { Set-PSReadLineOption -HistorySaveStyle SaveNothing };
    function global:prompt {
        $p = if ($pwd.Provider.Name -eq 'FileSystem') { $pwd.ProviderPath } else { '' };
        $tmp = $global:__atlas_prompt+'.tmp';
        [IO.File]::WriteAllText($tmp,$p);
        $global:__atlas_seq++;
        [IO.File]::Move($tmp, $global:__atlas_prompt+$global:__atlas_seq);
        'PS ' + $pwd + '> '
    }
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershell_does_not_interpolate_user_paths() {
        let dir = Path::new(r"C:\临时 ' dir $x & [a]");
        for engine in [ShellKind::PowerShell, ShellKind::WindowsPowerShell] {
            let args = engine.arguments(dir).unwrap();
            let args = args.to_string_lossy();
            assert!(args.starts_with("-NoLogo -NoProfile -NoExit -Command "));
            assert!(!args.contains("临时"));
            assert_eq!(args.matches('"').count(), 2);
            let env = String::from_utf16_lossy(&engine.environment(dir, dir));
            assert!(
                env.split('\0')
                    .any(|v| v == format!("ATLAS_GPUI_REPORT={}", dir.display()))
            );
            assert!(env.ends_with("\0\0"));
        }
    }
}
