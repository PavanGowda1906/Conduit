#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "my_application.h"

// Which GDK backend each Conduit process uses:
// - The helper processes (toasts, PC Mode taskbar) are X11 clients whenever an X display exists,
//   XWayland included: Wayland lets no client place its own windows, and Conduit's window
//   management (scrcpy tiling, hotkeys) works in X11 root coordinates.
// - The workspace window is native, except on virtual GPUs (VMware, VirtualBox, QEMU/virtio,
//   Parallels...): there Flutter renders its OpenGL frames but the native Wayland path never
//   presents them (a blank window), while XWayland does.
// A GDK_BACKEND set by the user always wins; CONDUIT_NATIVE_WAYLAND=1 keeps every process native.
//
// Renderer: Impeller, except on virtual GPUs, whose OpenGL ES drivers paint Impeller's first frame
// and then blank ones; Skia renders there. CONDUIT_RENDERER=impeller or =skia overrides.

static ConduitRole role_from_args(int argc, char** argv) {
  for (int i = 1; i < argc; i++) {
    if (strcmp(argv[i], "--toast-host") == 0) return CONDUIT_ROLE_TOAST;
    if (strcmp(argv[i], "--pcmode-host") == 0) return CONDUIT_ROLE_PCMODE;
  }
  return CONDUIT_ROLE_MAIN;
}

static bool env_set(const char* name) {
  const char* v = getenv(name);
  return v != nullptr && v[0] != '\0';
}

// The kernel driver of a DRM card is a paravirtual display adapter.
static bool virtual_gpu() {
  static const char* kVirtualDrivers[] = {"vmwgfx", "virtio_gpu", "virtio-gpu", "qxl", "bochs-drm", "bochs",
                                          "vboxvideo", "vboxsvga", "cirrus", "cirrus-qemu", "prl_vid", "hyperv_drm"};
  for (int card = 0; card < 4; card++) {
    char link[64];
    snprintf(link, sizeof(link), "/sys/class/drm/card%d/device/driver", card);
    char target[PATH_MAX];
    ssize_t n = readlink(link, target, sizeof(target) - 1);
    if (n <= 0) continue;
    target[n] = '\0';
    const char* name = strrchr(target, '/');
    name = name != nullptr ? name + 1 : target;
    for (const char* driver : kVirtualDrivers) {
      if (strcmp(name, driver) == 0) return true;
    }
  }
  return false;
}

int main(int argc, char** argv) {
  ConduitRole role = role_from_args(argc, argv);
  const bool vgpu = virtual_gpu();
  if (env_set("DISPLAY") && !env_set("GDK_BACKEND") && !env_set("CONDUIT_NATIVE_WAYLAND") &&
      !env_set("CONDUIT_HELPERS_NATIVE")) {
    if (role != CONDUIT_ROLE_MAIN || vgpu) {
      gdk_set_allowed_backends("x11");
    }
  }
  const char* renderer = getenv("CONDUIT_RENDERER");
  gboolean impeller = !vgpu;
  if (renderer != nullptr && strcmp(renderer, "impeller") == 0) impeller = TRUE;
  if (renderer != nullptr && strcmp(renderer, "skia") == 0) impeller = FALSE;
  g_autoptr(MyApplication) app = my_application_new(role, impeller);
  return g_application_run(G_APPLICATION(app), argc, argv);
}
