# Lele RAM

**Intelligent Adaptive Memory, CPU & Disk Health Manager for Linux (GTK4 / Artix / Non-Systemd Friendly)**

Lele RAM is a lightweight, native Rust + GTK4 desktop suite that monitors and optimizes system memory (RAM, PSI, ZRAM, swap, cgroup v2 `memory.reclaim`), tracks real-time CPU usage and temperature, manages grouped processes with app icons and `pkill`, and provides Hard Disk Sentinel-style S.M.A.R.T. storage diagnostics via **Disk Doctor**—all without relying on `systemd`.

---

## Features

- **Dashboard (RAM & CPU Monitor)**:
  - Live RAM usage, available memory, ZRAM compressed size, swap usage, and Memory Pressure (PSI) pill (`NORMAL`, `ELEVATED`, `CRITICAL`).
  - **CPU Monitor**: Real-time CPU usage percentage, 1m/5m/15m load average, thread count, CPU package temperature (`k10temp` / `coretemp` / `hwmon`), and processor model.
  - Multi-series live Cairo graph (`1m`, `5m`, `15m`, `1h` timeframes) + one-click **Clean Memory Now** button.
- **Processes (Grouped + App Icons + `pkill`)**:
  - Automatically groups multi-process apps (e.g., `brave (9 procs)`) with total RAM, total CPU %, and resolved desktop application icons.
  - Set per-app priority (`Protected`, `High`, `Normal`, `Low`), toggle protection, or terminate an entire app group with **`pkill`** (`pkill -x <name>`).
  - Expand any group to inspect individual PIDs and terminate a specific PID (`Kill PID`).
- **Memory Engine**:
  - Live kernel PSI (`some` / `full`), ZRAM compression ratio and savings, swap thrashing detection, and optimization event history.
- **Disk Doctor (Hard Disk Sentinel-style S.M.A.R.T. Diagnostics)**:
  - Instant unprivileged drive discovery (`lsblk`, `/sys/block`, `udevadm`) with partition/mount usage and session I/O stats.
  - One-click **Scan S.M.A.R.T. (Admin)** via `pkexec smartctl -a` to display Health %, Performance %, Temperature & Highest Temp, Power On Time, Estimated Remaining Lifetime, Total Written (TB/GB), Power Cycles, diagnostic verdicts, full S.M.A.R.T. attributes table, Short Self-Test runner, and text report export (`~/lele-disk-report.txt`).
- **Containers (Docker / Podman Explorer)**:
  - VS Code-style collapsible explorer for **Containers** (grouped by Compose project with Start/Stop/Restart All & Compose Down, live CPU/Mem stats, Logs, Shell/Exec, Inspect, Remove, and + Run Container), **Images** (grouped by repo/tag with Pull, Run, Inspect, Remove, Prune), **Registries** (Login, Logout, Search), **Networks**, **Volumes**, and **System Disk Usage / Prune**.
  - Auto-detects `podman` and `docker` with zero background polling (lazy-loaded on tab visit).
- **System Cleaner & Disk Analyzer (Mole + WinDirStat Inspired)**:
  - **Deep Clean**: Thumbnails, Trash, GPU shader caches, Dev/AUR caches (`pip`, `uv`, `npm`, `yarn`, `pnpm`, `cargo`, `go-build`, `yay`, `paru`, `gradle`, `maven`), and **safe Browser Cache cleaning** (Chrome, Chromium, Brave, Edge, Vivaldi, Firefox — strictly cache-only; passwords, cookies, and login sessions are never touched), plus optional `pkexec` system package/journal cache cleanup.
  - **Orphaned App Leftovers**: Detects leftover folders in `~/.config`, `~/.local/share`, and `~/.cache` from uninstalled apps (protected by a strict system/desktop whitelist and unchecked by default).
  - **Project Build Artifacts**: Scans chosen directories for heavy `node_modules`, `target`, `.venv`, `__pycache__`, `.dart_tool`, `.next`, `.nuxt`, `.gradle` folders.
  - **Disk Space Analyzer**: WinDirStat-style proportional color bar and ranked directory/file breakdown with drill-down and **File Manager** (`xdg-open`) integration.
- **DB Studio (HeidiSQL-style Universal SQL & NoSQL Manager)**:
  - **Multi-Engine Connectivity**: SQLite, PostgreSQL (CockroachDB/Supabase/Neon), MySQL, MariaDB, MongoDB, Redis, Elasticsearch/OpenSearch, DuckDB, ClickHouse, Cassandra/ScyllaDB, and Neo4j via native CLI drivers with **Connection Manager** profiles (`Development`, `Testing`, `Staging`, `Production` safety badge, Read-Only mode, SSL/TLS).
  - **HeidiSQL Workspace**: Left Object Explorer, Query Editor (`Run`, `Explain`, `Format`, `History`, bottom SQL log), Data Browser, Cairo **ER Diagram** generator, **Import/Export** (`CSV`, `TSV`, `JSON`, `SQL INSERT`, `Markdown`), **ORM Center** (project detection + model generation for Prisma, Drizzle, SQLAlchemy, Rust SQLx, Go GORM, Laravel Eloquent), and **Admin & Status** (`SHOW VARIABLES`, `PROCESSLIST`, `pg_stat_activity`, `INFO`).
- **System Info (Linux System Intelligence Dashboard)**:
  - Comprehensive hardware & OS explorer (`Overview & Health Score`, `CPU`, `Memory`, `GPU`, `Storage`, `Sensors/hwmon`, `Motherboard/BIOS/UEFI`, `Battery`, `Display`, `PCI`, `USB`, `Audio & Bluetooth`, `Network`, `OS/Kernel/Modules`, `Services` for OpenRC/runit/systemd/s6/dinit, `Security & CPU Mitigations`, `Software & Dev Env`, `Kernel Logs`).
  - Includes **Real Hardware Benchmark** (CPU single-core, RAM bandwidth, Disk read/write) and **Export Report** (`~/lele-sysinfo-report.md`).
- **Settings & System Tray**:
  - Configurable auto-optimization thresholds, cooldown, ZRAM capacity & algorithm (`lz4`, `zstd`, `lzo`, `lzo-rle`), foreground/DE protection, `vm.swappiness`, Light/Dark theme, and **Stop & Exit** (clean daemon shutdown + `pkill -x lele-ram`).
  - StatusNotifierItem (SNI) + DBusMenu system tray integration, desktop notifications, and `Open on Startup` autostart toggle.

---

## Architecture

| Crate / Binary | Path | Role |
|---|---|---|
| `lele-ramd` | `crates/lele-daemon` | Zero-dependency Rust background daemon. Monitors `/proc/*`, `/sys/block/zram*`, PSI, and executes cgroup v2 `memory.reclaim` via Unix socket IPC. |
| `lele-ram` | `crates/lele-gui` | Native GTK4 desktop application (`Dashboard`, `Processes`, `Memory Engine`, `Disk Doctor`, `Settings`, and System Tray). |
| `lele-ram-helper` | `crates/lele-helper` | Narrowly scoped privileged helper (`pkexec`) for `memory.reclaim`, `setup-zram`, and `set-swappiness`. |
| `lele-common` | `crates/lele-common` | Shared types, TOML configuration parser/serializer, and IPC protocol. |

---

## Prerequisites

### Build Dependencies
- **Rust toolchain** (`cargo`, `rustc` — edition 2021)
- **GTK4 development libraries** (`gtk4`, `pkg-config`, `cairo`, `glib`)

### Runtime Dependencies (Recommended)
- `smartmontools` (`smartctl`) — required for Disk Doctor S.M.A.R.T. scans and self-tests
- `util-linux` (`lsblk`) & `udev` (`udevadm`) — physical drive & partition discovery
- `procps-ng` (`pkill`) — process group termination and Stop & Exit
- `polkit` (`pkexec`) — privilege elevation for S.M.A.R.T. scans, ZRAM setup, and `lele-ram-helper`
- `podman` / `docker` (optional) — required for the Containers tab (`podman-compose` / `docker compose` for Compose projects)

Example on Arch / Artix Linux:
```sh
sudo pacman -S rust gtk4 pkgconf smartmontools util-linux procps-ng polkit
```

---

## Build

```sh
git clone <repo-url>
cd lele-ram
cargo build --release --workspace
```

Compiled binaries are placed in `target/release/`:
- `target/release/lele-ramd`
- `target/release/lele-ram`
- `target/release/lele-ram-helper`

---

## Installation

### Option 1: User-Local Install (Start Menu + `~/.local/bin`)
Does not require root for the GUI & daemon:
```sh
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
install -m 755 target/release/lele-ram ~/.local/bin/lele-ram
install -m 755 target/release/lele-ramd ~/.local/bin/lele-ramd
install -m 644 data/lele-ram.png ~/.local/share/icons/hicolor/256x256/apps/lele-ram.png
sed "s|^Exec=lele-ram$|Exec=$HOME/.local/bin/lele-ram|" data/lele-ram.desktop > ~/.local/share/applications/lele-ram.desktop
update-desktop-database ~/.local/share/applications 2>/dev/null || true
```
Make sure `~/.local/bin` is in your `PATH`. Launching `lele-ram` from the Start Menu will automatically start `lele-ramd` in the background if it isn't running yet.

### Option 2: System-Wide Install (Recommended for Privileged ZRAM / `memory.reclaim`)
```sh
sudo install -Dm755 target/release/lele-ramd /usr/local/bin/lele-ramd
sudo install -Dm755 target/release/lele-ram /usr/local/bin/lele-ram
sudo install -Dm755 target/release/lele-ram-helper /usr/local/bin/lele-ram-helper
sudo install -Dm644 data/lele-ram.desktop /usr/local/share/applications/lele-ram.desktop
sudo install -Dm644 data/lele-ram.png /usr/local/share/icons/hicolor/256x256/apps/lele-ram.png
sudo update-desktop-database /usr/local/share/applications 2>/dev/null || true
```

### Init Integration (Optional System Daemon — No systemd)

- **OpenRC**:
  ```sh
  sudo install -Dm755 init/openrc/lele-ramd /etc/init.d/lele-ramd
  sudo rc-update add lele-ramd default
  sudo rc-service lele-ramd start
  ```
- **runit**:
  ```sh
  sudo cp -r init/runit/lele-ramd /etc/runit/sv/
  sudo ln -s /etc/runit/sv/lele-ramd /run/runit/service/
  ```
- **s6**:
  ```sh
  sudo cp -r init/s6/lele-ramd /etc/s6/sv/
  ```

---

## CLI Usage & Diagnostics

```sh
lele-ramd --check    # Check kernel capabilities (PSI, ZRAM, cgroup v2, memory.reclaim, helper)
lele-ramd --status   # Print current RAM, PSI, ZRAM, and tracked process summary
lele-ramd --clean    # Run a single safe memory optimization pass
lele-ramd --daemon   # Run background monitoring daemon
```

---

## Configuration & Data Paths

- **User config**: `$XDG_CONFIG_HOME/lele-ram/config.toml` or `~/.config/lele-ram/config.toml` (system fallback: `/etc/lele-ram/config.toml`)
- **IPC socket**: `$LELE_RAM_SOCKET`, `/run/lele-ram/lele-ram.sock`, `$XDG_RUNTIME_DIR/lele-ram.sock`, or `/tmp/lele-ram.sock`
- **Autostart entry**: `~/.config/autostart/lele-ram.desktop` (toggled via Tray → *Open on Startup*)
- **Disk Doctor report**: `~/lele-disk-report.txt` (via *Export Report*)

---

## Testing

```sh
cargo test --workspace
```
