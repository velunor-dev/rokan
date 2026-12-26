# Fish integration. The bootstrap passes it to a login fish as the init command (-C), which runs
# after config.fish. It also works pasted into ~/.config/fish/config.fish, and is skipped when
# __rokan_prompt already exists or fish is 4.0 or newer (fish 4 sends these marks itself).
# __rokan_prompt (fish_prompt event) sends OSC 7 with the working directory URL-encoded by
# `string escape --style=url` (every byte outside A-Za-z0-9/._~- as %XX) and 133;A;
# __rokan_preexec (fish_preexec) sends 133;C; __rokan_postexec (fish_postexec) sends 133;D with
# the command's status. Each handler returns the status it got.
# shortcut: 133;A goes out before fish draws the prompt, so a prompt that fish erases and draws
# again (a window resize) loses its mark, keep until fish 3 is rare.
# >>> manual install
if string match -qr -- "^[0-3]\." "$version"; and not functions -q __rokan_prompt
    function __rokan_prompt --on-event fish_prompt
        set -l __rokan_status $status
        printf "\e]7;file://%s%s\a\e]133;A\a" "$hostname" (string escape --style=url -- $PWD)
        return $__rokan_status
    end
    function __rokan_preexec --on-event fish_preexec
        set -l __rokan_status $status
        printf "\e]133;C\a"
        return $__rokan_status
    end
    function __rokan_postexec --on-event fish_postexec
        set -l __rokan_status $status
        printf "\e]133;D;%s\a" $__rokan_status
        return $__rokan_status
    end
end
