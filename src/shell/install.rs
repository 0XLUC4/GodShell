use std::path::PathBuf;

pub struct Installer {
    pub program: PathBuf,
    pub args: Vec<String>,
}

pub fn for_command(name: &str) -> Option<Result<Installer, String>> {
    Some(platform_installer(package(name)?))
}

fn package(name: &str) -> Option<&'static str> {
    match name {
        "git" => Some("git"),
        "vim" => Some("vim"),
        _ if cfg!(windows) && name.eq_ignore_ascii_case("git") => Some("git"),
        _ if cfg!(windows) && name.eq_ignore_ascii_case("vim") => Some("vim"),
        _ => None,
    }
}

#[cfg(windows)]
fn platform_installer(name: &str) -> Result<Installer, String> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return Err("LOCALAPPDATA is required for installation".into());
    };
    let winget = local
        .join("Microsoft")
        .join("WindowsApps")
        .join("winget.exe");
    if !winget.is_file() {
        return Err(format!(
            "WinGet is required to install {name} (install Windows App Installer)"
        ));
    }
    let (package, folder) = if name == "git" {
        ("Git.Git", "Git")
    } else {
        ("vim.vim", "Vim")
    };
    let location = local.join("Programs").join(folder);
    let mut args: Vec<String> = [
        "install",
        "--id",
        package,
        "--exact",
        "--source",
        "winget",
        "--scope",
        "user",
        "--silent",
        "--disable-interactivity",
        "--accept-package-agreements",
        "--accept-source-agreements",
        "--location",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    args.push(location.to_string_lossy().into_owned());
    Ok(Installer {
        program: winget,
        args,
    })
}

#[cfg(target_os = "linux")]
fn platform_installer(name: &str) -> Result<Installer, String> {
    let managers: &[(&str, &[&str])] = &[
        ("apt-get", &["install", "-y"]),
        ("dnf", &["install", "-y"]),
        ("yum", &["install", "-y"]),
        ("pacman", &["-S", "--needed", "--noconfirm"]),
        ("zypper", &["--non-interactive", "install"]),
        ("apk", &["add"]),
    ];
    let (manager, flags) = managers
        .iter()
        .find_map(|(manager, flags)| system_program(manager).map(|path| (path, *flags)))
        .ok_or_else(|| format!("no supported Linux package manager found to install {name}"))?;

    let mut args = Vec::new();
    // SAFETY: geteuid has no arguments or preconditions.
    let program = if unsafe { libc::geteuid() } == 0 {
        manager
    } else {
        let sudo = system_program("sudo")
            .ok_or_else(|| format!("installing {name} requires sudo or a root session"))?;
        args.push("--".into());
        args.push(manager.to_string_lossy().into_owned());
        sudo
    };
    args.extend(flags.iter().map(|flag| (*flag).into()));
    args.push(name.into());
    Ok(Installer { program, args })
}

#[cfg(target_os = "linux")]
fn system_program(name: &str) -> Option<PathBuf> {
    ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]
        .into_iter()
        .map(|dir| PathBuf::from(dir).join(name))
        .find(|path| path.is_file())
}

#[cfg(target_os = "macos")]
fn platform_installer(name: &str) -> Result<Installer, String> {
    let program = homebrew_program("brew")
        .ok_or_else(|| format!("Homebrew is required to install {name} (https://brew.sh)"))?;
    Ok(Installer {
        program,
        args: vec!["install".into(), name.into()],
    })
}

#[cfg(target_os = "macos")]
fn homebrew_program(name: &str) -> Option<PathBuf> {
    ["/opt/homebrew/bin", "/usr/local/bin"]
        .into_iter()
        .map(|dir| PathBuf::from(dir).join(name))
        .find(|path| path.is_file())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn platform_installer(name: &str) -> Result<Installer, String> {
    Err(format!(
        "automatic installation of {name} is unavailable on this platform"
    ))
}

pub fn find_program(name: &str, state: &super::State) -> Option<PathBuf> {
    let found = state.find_program(name);
    #[cfg(target_os = "linux")]
    if found.is_none() && package(name).is_some() {
        return system_program(name);
    }
    #[cfg(target_os = "macos")]
    if package(name).is_some() {
        if name == "git" && found.as_deref() == Some(std::path::Path::new("/usr/bin/git")) {
            // Apple's git is a launcher until the Command Line Tools are installed.
            if std::process::Command::new("/usr/bin/xcode-select")
                .arg("-p")
                .output()
                .is_ok_and(|output| !output.status.success())
            {
                return homebrew_program(name);
            }
        } else if found.is_none() {
            return homebrew_program(name);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_git_and_vim_have_automatic_installers() {
        assert_eq!(package("git"), Some("git"));
        assert_eq!(package("vim"), Some("vim"));
        assert_eq!(package("VIM"), cfg!(windows).then_some("vim"));
        assert_eq!(package("nvim"), None);
        assert_eq!(package("./git"), None);
    }
}
