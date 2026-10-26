#include "app_icon.h"

#include <glib/gstdio.h>

#include <utime.h>
#include <cstring>

// One window per process, so the state is file-wide.
static GtkWindow* window = nullptr;
static FlMethodChannel* channel = nullptr;

// Marks a .desktop file as written here, and so ours to rewrite.
static const char kManagedKey[] = "X-Stash-Managed=true";

static gchar* exe_path() {
  g_autoptr(GError) error = nullptr;
  gchar* path = g_file_read_link("/proc/self/exe", &error);
  if (path == nullptr) g_warning("App icon: no exe path: %s", error->message);
  return path;
}

// Names come from Dart; anything but a plain lowercase word could escape the
// icon directory.
static gboolean valid_name(const gchar* name) {
  if (name == nullptr || *name == '\0') return FALSE;
  for (const gchar* c = name; *c != '\0'; c++) {
    if (!g_ascii_islower(*c)) return FALSE;
  }
  return TRUE;
}

// Writes |contents| to |path|, creating its directory, unless it already
// holds exactly that. Returns whether the file changed.
static gboolean write_if_changed(const gchar* path, const gchar* contents,
                                 gsize length) {
  g_autofree gchar* old = nullptr;
  gsize old_length = 0;
  if (g_file_get_contents(path, &old, &old_length, nullptr) &&
      old_length == length && memcmp(old, contents, length) == 0) {
    return FALSE;
  }
  g_autofree gchar* dir = g_path_get_dirname(path);
  g_mkdir_with_parents(dir, 0755);
  g_autoptr(GError) error = nullptr;
  if (!g_file_set_contents(path, contents, length, &error)) {
    g_warning("App icon: could not write %s: %s", path, error->message);
    return FALSE;
  }
  return TRUE;
}

// Quotes |path| for a .desktop Exec key: double quotes with ", `, $ and \
// escaped, then \ escaped again as the key's value.
static gchar* desktop_exec(const gchar* path) {
  GString* quoted = g_string_new("\"");
  for (const gchar* c = path; *c != '\0'; c++) {
    if (strchr("\"`$\\", *c) != nullptr) g_string_append_c(quoted, '\\');
    g_string_append_c(quoted, *c);
  }
  g_string_append_c(quoted, '"');
  g_autofree gchar* value = g_string_free(quoted, FALSE);
  g_auto(GStrv) parts = g_strsplit(value, "\\", -1);
  return g_strjoinv("\\\\", parts);
}

// Writes the user's .desktop file for this binary, unless a package or the
// user already has one of their own.
static void install_desktop_file(const gchar* exe) {
  g_autofree gchar* file_name = g_strconcat(APPLICATION_ID, ".desktop", nullptr);
  for (const gchar* const* dir = g_get_system_data_dirs(); *dir != nullptr;
       dir++) {
    g_autofree gchar* path =
        g_build_filename(*dir, "applications", file_name, nullptr);
    if (g_file_test(path, G_FILE_TEST_EXISTS)) return;
  }
  g_autofree gchar* path = g_build_filename(
      g_get_user_data_dir(), "applications", file_name, nullptr);
  g_autofree gchar* existing = nullptr;
  if (g_file_get_contents(path, &existing, nullptr, nullptr) &&
      strstr(existing, kManagedKey) == nullptr) {
    return;
  }
  g_autofree gchar* exec = desktop_exec(exe);
  g_autofree gchar* contents = g_strdup_printf(
      "[Desktop Entry]\n"
      "Type=Application\n"
      "Name=Stash\n"
      "Comment=End-to-end encrypted personal sync for notes, links and files\n"
      "Exec=%s\n"
      "Icon=%s\n"
      "StartupWMClass=%s\n"
      "Terminal=false\n"
      "Categories=Utility;\n"
      "%s\n",
      exec, APPLICATION_ID, APPLICATION_ID, kManagedKey);
  write_if_changed(path, contents, strlen(contents));
}

// Copies the variant's PNG into the user's hicolor theme under the app ID.
static void install_theme_icon(const gchar* source) {
  g_autofree gchar* data = nullptr;
  gsize length = 0;
  if (!g_file_get_contents(source, &data, &length, nullptr)) return;
  g_autofree gchar* theme =
      g_build_filename(g_get_user_data_dir(), "icons", "hicolor", nullptr);
  g_autofree gchar* file_name = g_strconcat(APPLICATION_ID, ".png", nullptr);
  // The generated PNGs are 512px.
  g_autofree gchar* path =
      g_build_filename(theme, "512x512", "apps", file_name, nullptr);
  if (write_if_changed(path, data, length)) {
    // Icon theme caches check the theme directory's mtime.
    g_utime(theme, nullptr);
  }
}

static void set_icon(const gchar* name) {
  g_autofree gchar* exe = exe_path();
  if (exe == nullptr) return;
  g_autofree gchar* exe_dir = g_path_get_dirname(exe);
  g_autofree gchar* png = g_strconcat(name, ".png", nullptr);
  g_autofree gchar* source =
      g_build_filename(exe_dir, "data", "flutter_assets", "assets", "icon",
                       "app", png, nullptr);
  g_autoptr(GError) error = nullptr;
  if (!gtk_window_set_icon_from_file(window, source, &error)) {
    g_warning("App icon: could not load %s: %s", source, error->message);
    return;
  }
  install_theme_icon(source);
  install_desktop_file(exe);
}

static void method_call_cb(FlMethodChannel* method_channel, FlMethodCall* call,
                           gpointer data) {
  if (strcmp(fl_method_call_get_name(call), "setIcon") != 0) {
    fl_method_call_respond_not_implemented(call, nullptr);
    return;
  }
  FlValue* args = fl_method_call_get_args(call);
  const gchar* name = args != nullptr &&
                              fl_value_get_type(args) == FL_VALUE_TYPE_STRING
                          ? fl_value_get_string(args)
                          : nullptr;
  if (!valid_name(name)) {
    fl_method_call_respond_error(call, "bad_args", "Unknown app icon", nullptr,
                                 nullptr);
    return;
  }
  set_icon(name);
  fl_method_call_respond_success(call, nullptr, nullptr);
}

void app_icon_attach(FlView* view, GtkWindow* app_window) {
  window = app_window;
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  channel = fl_method_channel_new(
      fl_engine_get_binary_messenger(fl_view_get_engine(view)),
      "stash/app_icon", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, method_call_cb, nullptr,
                                            nullptr);
}
