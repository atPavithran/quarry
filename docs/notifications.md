# Notifications

On Linux, two timers can look for new issues once a day, and check your started issues every 30 minutes. Neither uses Claude.

```sh
cp systemd/* ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now quarry-check.timer quarry-refresh.timer
```
