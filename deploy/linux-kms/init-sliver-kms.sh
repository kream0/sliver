#!/bin/sh
# SLIVER Bare-Metal Linux DRM/KMS & Minimal Wayland (`cage`) Appliance PID-1 / Init Entry
# Boots a stripped Alpine or Buildroot image straight into SLIVER (<150ms cold start, zero X11).
set -eu

mount -t proc proc /proc 2>/dev/null || true
mount -t sysfs sysfs /sys 2>/dev/null || true
mount -t devtmpfs devtmpfs /dev 2>/dev/null || true

export XDG_RUNTIME_DIR="/run/sliver-runtime"
mkdir -p "$XDG_RUNTIME_DIR"
chmod 0700 "$XDG_RUNTIME_DIR"

export WGPU_BACKEND="vulkan"
export SLIVER_SNAPSHOT_DB="/var/lib/sliver/workspaces.sqlite3"
mkdir -p /var/lib/sliver

# Mode A: If single-app `cage` Wayland compositor is installed (multi-monitor + IME), wrap SLIVER
if command -v cage >/dev/null 2>&1; then
    exec cage -s -- /usr/bin/sliver boot --kiosk
fi

# Mode B: Direct DRM/KMS + libinput scanout via Vulkan VK_EXT_acquire_drm_display
exec /usr/bin/sliver boot --drm
