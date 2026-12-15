# Configure Seyal

Seyal reads TOML from `~/.config/seyal/config.toml` by default. Set `SEYAL_CONFIG` to use another file. Initialize a starter file and check it before relying on your changes:

```sh
seyal --ctl config path
seyal --ctl config init
seyal --ctl config check
```

Initialization preserves an existing file. The running service checks the file for changes, or you can choose **Reload configuration** in the action palette. A TOML syntax error leaves the last good configuration active. Use `config check` to find the field or line that needs attention.

For example, update the corresponding sections in your existing file:

```toml
version = 1

[term]
font_size = 15
theme = "dark"

[keys]
split_right = "cmd+d"
```

Built-in defaults apply first, then the file, then runtime settings. If a file edit appears to have no effect, inspect `seyal --ctl settings.list` for the setting in use. Press **Cmd+?** to inspect effective shortcuts and conflicts.

See the [configuration reference](https://github.com/seyal-org/seyal/blob/main/docs/config.md) and [example configuration](https://github.com/seyal-org/seyal/blob/main/docs/config.example.toml) for themes, shell integration, and optional agent hooks.

[Continue with the CLI](cli.md) or [fix a configuration problem](troubleshooting.md).
