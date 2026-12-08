# 待受（常駐モニタ）の自動起動 / Automatic resident monitor

## 動き

待受（`t1-keyboard-config --monitor`）は、次のどれかがオンのあいだ **自動で起動** します。
手動で開始する操作はありません。

| 機能 | 設定 |
| --- | --- |
| ダイヤルの音量・モード切り替え、押しながらひねるプリセット切り替え | ダイヤル画面「ノブの押し込み」が「音量モード切り替え」（既定） |
| ノブ長押し＋KEY1〜KEY3 のプリセット切り替え | `preset_jump.enabled` |
| ペア押し | `chords.enabled` |

- 設定を保存した時点と、画面を開いた時点で、待受を起動または停止します。
- 全部オフ（ノブを「キー割り当て」にして、2つのトグルもオフ）にすると、待受を止めます。
- 待受が落ちても、画面を開いているあいだは 30 秒おきに自動でやり直します。
- 二重起動はしません。Windows は名前付きミューテックス（`Local\T1CustomizerMonitor`）、
  Linux はロックファイルで 1 つに制限し、pid ファイルの番号がこのアプリの待受のものかも確認します。

## ログイン時の起動

必要な機能がオンのあいだ、ログイン時にも待受が起動します。すべてオフにすると登録を外します。

| OS | 場所 |
| --- | --- |
| Windows | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` の `T1-Customizer-Monitor`（GUI 版の exe に `--monitor` を付けた形。コンソール窓は出ません） |
| Linux | `~/.config/autostart/t1-customizer-monitor.desktop`（`$XDG_CONFIG_HOME` を優先） |
| macOS | 未対応 |

インストーラーの「ログオン時に起動する」（`T1-Customizer`、画面を開く）とは別の登録です。

## 状態表示と起動できないとき

ダイヤル画面の上部に「待受中（使用中の機能: …）」「停止中（必要な機能がオフ）」
「停止中（起動失敗: …）」を表示します。待受が動いていても使えない機能があるときは、
原因と直し方を続けて表示します。待受は原因を状態フォルダの `monitor_status.json` に書きます。

| 原因 | 意味 | 直し方 |
| --- | --- | --- |
| `uinput` | Linux で `/dev/uinput` に書き込めない。長押し＋KEY とペア押しが使えない | `sudo usermod -aG input $USER` と、下の udev ルール。ログインし直す |
| `input_permission` | Linux で T1 の入力デバイスを開けない | `sudo usermod -aG input $USER`、ログインし直す |
| `no_device` | T1 が見つからない | USB を確認。つなぐと自動で動き出す |
| `grab` | T1 の入力を独占できない（他のアプリが使用中） | 他のアプリを閉じる。自動でやり直す |
| `hook` | Windows のキーフックを設定できない | セキュリティソフトを確認し、再起動 |
| `audio` | Linux で `wpctl` が無い。ダイヤルで音量を変えられない | `wireplumber` を入れる |
| `spawn` / `exited` | 待受のプロセスを起動できない・すぐ終了した | `monitor.log` を確認 |

`/dev/uinput` 用の udev ルール（`/etc/udev/rules.d/99-t1-uinput.rules`）:

```
KERNEL=="uinput", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"
```

```
sudo udevadm control --reload && sudo udevadm trigger
sudo modprobe uinput                                           # /dev/uinput が無いとき
echo uinput | sudo tee /etc/modules-load.d/uinput.conf         # 毎回読み込む
```

`input` グループのメンバーは、すべてのキーボード入力を読め、キー入力を注入できます。
共用の PC では、この権限を渡してよいか確認してください。

## 未検証

実機（T1 本体）と、Windows・Linux の実際のログイン時の起動は未検証です。
