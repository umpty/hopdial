<img src=".github/logo.svg" width="72" height="72" alt="">

# hopdial

Plays live television from a playlist and any video file.

Not released yet.

## Install and update

Linux and macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/umpty/install/main/install.sh | sh -s -- hopdial
```

Windows:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/umpty/install/main/install.ps1))) -Name hopdial
```

Run the same command again to update. With Homebrew: `brew install umpty/tap/hopdial` and `brew upgrade`.

## Usage

```sh
hopdial
```

## Development

```sh
make check
```

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
