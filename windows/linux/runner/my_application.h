#ifndef FLUTTER_MY_APPLICATION_H_
#define FLUTTER_MY_APPLICATION_H_

#include <gtk/gtk.h>

G_DECLARE_FINAL_TYPE(MyApplication, my_application, MY, APPLICATION, GtkApplication)

/// Which window this process hosts (chosen from the command line in main.cc).
typedef enum {
  CONDUIT_ROLE_MAIN,
  CONDUIT_ROLE_TOAST,
  CONDUIT_ROLE_PCMODE,
} ConduitRole;

/**
 * my_application_new:
 * @role: the workspace, the toast host or the PC Mode host.
 * @impeller: whether Flutter renders with Impeller (else Skia).
 *
 * Returns: a new #MyApplication.
 */
MyApplication* my_application_new(ConduitRole role, gboolean impeller);

#endif  // FLUTTER_MY_APPLICATION_H_
