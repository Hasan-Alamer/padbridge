//! Which program is in front, so that settings can follow the game.

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Parts of Windows and this program. They come and go while the game goes on.
const SHELL: &[&str] = &[
    "explorer.exe", "applicationframehost.exe", "searchhost.exe", "searchapp.exe", "searchui.exe", "lockapp.exe",
    "startmenuexperiencehost.exe", "shellexperiencehost.exe", "textinputhost.exe", "taskmgr.exe",
    "padbridge-ui.exe",
];

/// Shops, chats, browsers and tools, which nobody wants to choose as a game.
const NOT_GAMES: &[&str] = &[
    "systemsettings.exe", "windowsterminal.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "conhost.exe", "notepad.exe",
    "openwith.exe", "snippingtool.exe", "screenclippinghost.exe", "msiexec.exe", "consent.exe",
    "epicgameslauncher.exe", "epicwebhelper.exe", "steam.exe", "steamwebhelper.exe", "battle.net.exe", "eadesktop.exe",
    "ealauncher.exe", "origin.exe", "upc.exe", "ubisoftconnect.exe", "galaxyclient.exe", "gog galaxy.exe",
    "riotclientux.exe", "riotclientservices.exe", "xboxpcapp.exe", "rockstarservice.exe", "launcher.exe",
    "discord.exe", "whatsapp.exe", "whatsapp.root.exe", "telegram.exe", "slack.exe", "teams.exe", "ms-teams.exe", "zoom.exe", "spotify.exe",
    "chrome.exe", "msedge.exe", "firefox.exe", "opera.exe", "brave.exe", "vivaldi.exe",
    "claude.exe", "code.exe", "obs64.exe", "nvidia app.exe", "nvcontainer.exe", "ds4windows.exe", "hidhideclient.exe",
];

pub fn is_shell(program: &str) -> bool {
    SHELL.contains(&program)
}

pub fn is_game(program: &str) -> bool {
    !is_shell(program) && !NOT_GAMES.contains(&program)
}

/// The file name of the program in front, in lower case.
pub fn program() -> Option<String> {
    let mut name = [0u16; 1024];
    let mut len = name.len() as u32;
    // SAFETY: the buffers are valid for the calls and the handle is closed once.
    let ok = unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut len);
        CloseHandle(process);
        ok
    };
    let path = String::from_utf16_lossy(&name[..len as usize]);
    (ok != 0).then(|| path.rsplit('\\').next().unwrap_or("").to_lowercase()).filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shops_and_chats_are_no_games() {
        assert!(["celeste.exe", "eldenring.exe"].iter().all(|p| is_game(p)));
        assert!(["epicgameslauncher.exe", "claude.exe", "steam.exe"].iter().all(|p| !is_game(p)));
        assert!(NOT_GAMES.iter().chain(SHELL).all(|p| *p == p.to_lowercase()));
    }
}
