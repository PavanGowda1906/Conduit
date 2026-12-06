#include "my_application.h"

#include <flutter_linux/flutter_linux.h>
#include <limits.h>
#include <unistd.h>

#include <string>

#include "flutter/generated_plugin_registrant.h"

// Conduit for Linux runs one binary in three roles (see main.cc):
// - the workspace (native Wayland or X11), a single instance: a second launch raises the first;
// - `--toast-host`: floating notification toasts. Transparent, never takes focus, kept above
//   other windows, no taskbar entry (the Mac app's non-activating NSPanel);
// - `--pcmode-host`: the PC Mode taskbar strip and its popovers. Like a toast but it may take
//   focus for its search field.
// Helper windows run on X11 (XWayland on a Wayland session) so Dart can place them in the same
// root coordinates the window manager integration uses (rust/host/src/linux_x11.rs).
// No window shows itself on the first frame: Dart positions and shows every window
// (window_manager), so nothing flashes at the wrong size or place.

struct _MyApplication {
  GtkApplication parent_instance;
  ConduitRole role;
  gboolean impeller;
  GtkWindow* window;
  char** dart_entrypoint_arguments;
};

G_DEFINE_TYPE(MyApplication, my_application, GTK_TYPE_APPLICATION)

// The 1024 px app icon shipped in the Flutter assets, next to the binary.
static void set_default_icon() {
  char exe[PATH_MAX];
  ssize_t n = readlink("/proc/self/exe", exe, sizeof(exe) - 1);
  if (n <= 0) return;
  exe[n] = '\0';
  std::string dir(exe);
  dir = dir.substr(0, dir.find_last_of('/'));
  std::string icon = dir + "/data/flutter_assets/assets/tray/app_icon_1024.png";
  g_autoptr(GError) error = nullptr;
  if (!gtk_window_set_default_icon_from_file(icon.c_str(), &error)) {
    gtk_window_set_default_icon_name(APPLICATION_ID);
  }
}

// Helper windows: an RGBA visual so the transparent corners around the cards stay transparent.
static void make_transparent(GtkWindow* window, FlView* view) {
  GdkScreen* screen = gtk_window_get_screen(window);
  GdkVisual* visual = gdk_screen_get_rgba_visual(screen);
  if (visual != nullptr && gdk_screen_is_composited(screen)) {
    gtk_widget_set_visual(GTK_WIDGET(window), visual);
  }
  gtk_widget_set_app_paintable(GTK_WIDGET(window), TRUE);
  GdkRGBA clear = {0, 0, 0, 0};
  fl_view_set_background_color(view, &clear);
}

static void style_helper_window(GtkWindow* window, ConduitRole role) {
  gtk_window_set_decorated(window, FALSE);
  gtk_window_set_skip_taskbar_hint(window, TRUE);
  gtk_window_set_skip_pager_hint(window, TRUE);
  gtk_window_set_keep_above(window, TRUE);
  gtk_window_set_resizable(window, FALSE);
  if (role == CONDUIT_ROLE_TOAST) {
    gtk_window_set_title(window, "Conduit Alerts");
    gtk_window_set_type_hint(window, GDK_WINDOW_TYPE_HINT_NOTIFICATION);
    gtk_window_set_accept_focus(window, FALSE);
    gtk_window_set_focus_on_map(window, FALSE);
  } else {
    gtk_window_set_title(window, "Conduit PC Mode");
    gtk_window_set_type_hint(window, GDK_WINDOW_TYPE_HINT_UTILITY);
  }
}

// Implements GApplication::activate. A second launch of the workspace lands here in the first
// instance (GApplication uniqueness over D-Bus): bring the existing window forward.
static void my_application_activate(GApplication* application) {
  MyApplication* self = MY_APPLICATION(application);
  if (self->window != nullptr) {
    gtk_widget_show(GTK_WIDGET(self->window));
    gtk_window_present(self->window);
    return;
  }

  GtkWindow* window = GTK_WINDOW(gtk_application_window_new(GTK_APPLICATION(application)));
  self->window = window;
  g_object_add_weak_pointer(G_OBJECT(window), reinterpret_cast<gpointer*>(&self->window));

  g_autoptr(FlDartProject) project = fl_dart_project_new();
  fl_dart_project_set_dart_entrypoint_arguments(project, self->dart_entrypoint_arguments);
  fl_dart_project_set_enable_impeller(project, self->impeller);
  FlView* view = fl_view_new(project);

  if (self->role == CONDUIT_ROLE_MAIN) {
    // The workspace draws its own caption (hidden title bar, like the Mac window); Dart sets the
    // final size and shows the window.
    gtk_window_set_title(window, "Conduit");
    gtk_window_set_default_size(window, 1120, 740);
    GdkRGBA background;
    gdk_rgba_parse(&background, "#1b1b1f");
    fl_view_set_background_color(view, &background);
  } else {
    style_helper_window(window, self->role);
    gtk_window_set_default_size(window, 360, 120);
    make_transparent(window, view);
  }

  gtk_widget_show(GTK_WIDGET(view));
  gtk_container_add(GTK_CONTAINER(window), GTK_WIDGET(view));
  // Realize without showing: Flutter can render, and Dart shows the window when it is ready.
  gtk_widget_realize(GTK_WIDGET(view));

  fl_register_plugins(FL_PLUGIN_REGISTRY(view));

  if (self->role != CONDUIT_ROLE_TOAST) {
    gtk_widget_grab_focus(GTK_WIDGET(view));
  }
}

// Implements GApplication::local_command_line.
static gboolean my_application_local_command_line(GApplication* application, gchar*** arguments,
                                                  int* exit_status) {
  MyApplication* self = MY_APPLICATION(application);
  // Strip out the first argument as it is the binary name.
  self->dart_entrypoint_arguments = g_strdupv(*arguments + 1);

  g_autoptr(GError) error = nullptr;
  if (!g_application_register(application, nullptr, &error)) {
    // No session bus: run without single-instance support rather than not at all.
    g_warning("Conduit: running without single-instance support: %s", error->message);
  }

  // A remote instance means the workspace is already running: this activates it and exits.
  g_application_activate(application);
  *exit_status = 0;
  return TRUE;
}

// Implements GApplication::startup.
static void my_application_startup(GApplication* application) {
  G_APPLICATION_CLASS(my_application_parent_class)->startup(application);
  set_default_icon();
}

// Implements GApplication::shutdown.
static void my_application_shutdown(GApplication* application) {
  G_APPLICATION_CLASS(my_application_parent_class)->shutdown(application);
}

// Implements GObject::dispose.
static void my_application_dispose(GObject* object) {
  MyApplication* self = MY_APPLICATION(object);
  g_clear_pointer(&self->dart_entrypoint_arguments, g_strfreev);
  G_OBJECT_CLASS(my_application_parent_class)->dispose(object);
}

static void my_application_class_init(MyApplicationClass* klass) {
  G_APPLICATION_CLASS(klass)->activate = my_application_activate;
  G_APPLICATION_CLASS(klass)->local_command_line = my_application_local_command_line;
  G_APPLICATION_CLASS(klass)->startup = my_application_startup;
  G_APPLICATION_CLASS(klass)->shutdown = my_application_shutdown;
  G_OBJECT_CLASS(klass)->dispose = my_application_dispose;
}

static void my_application_init(MyApplication* self) {
  self->role = CONDUIT_ROLE_MAIN;
  self->impeller = TRUE;
  self->window = nullptr;
}

MyApplication* my_application_new(ConduitRole role, gboolean impeller) {
  // The program name is the application id, so desktops match windows to conduit.desktop and
  // the Wayland app_id is stable.
  g_set_prgname(APPLICATION_ID);

  // Only the workspace is unique; every helper process is its own application.
  GApplicationFlags flags = role == CONDUIT_ROLE_MAIN ? G_APPLICATION_DEFAULT_FLAGS : G_APPLICATION_NON_UNIQUE;
  MyApplication* app = MY_APPLICATION(
      g_object_new(my_application_get_type(), "application-id", APPLICATION_ID, "flags", flags, nullptr));
  app->role = role;
  app->impeller = impeller;
  return app;
}
