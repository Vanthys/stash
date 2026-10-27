#include "system_accent.h"

#include <gtk/gtk.h>

#include <cmath>
#include <cstring>
#include <initializer_list>

// One view per process, so the state is file-wide.
static FlView* view = nullptr;
static FlMethodChannel* channel = nullptr;
static GDBusConnection* bus = nullptr;
static GFileMonitor* css_monitor = nullptr;
static GtkCssProvider* user_css = nullptr;
static guint css_reload_source = 0;

static const char kPortalName[] = "org.freedesktop.portal.Desktop";
static const char kPortalPath[] = "/org/freedesktop/portal/desktop";
static const char kSettings[] = "org.freedesktop.portal.Settings";
static const char kNamespace[] = "org.freedesktop.appearance";
static const char kKey[] = "accent-color";

static FlValue* argb_value(double r, double g, double b) {
  auto byte = [](double v) { return static_cast<int64_t>(lround(v * 255)); };
  return fl_value_new_int(0xFF000000 | byte(r) << 16 | byte(g) << 8 | byte(b));
}

// The portal's accent, an (ddd) of sRGB values from 0 to 1. Out of range
// means the user hasn't picked one. Null then, or if |value| isn't one.
static FlValue* portal_accent(GVariant* value) {
  // Read wraps the value in another variant; ReadOne and the signal don't.
  g_autoptr(GVariant) inner = nullptr;
  while (value != nullptr && g_variant_is_of_type(value, G_VARIANT_TYPE_VARIANT)) {
    GVariant* unwrapped = g_variant_get_variant(value);
    g_clear_pointer(&inner, g_variant_unref);
    inner = unwrapped;
    value = inner;
  }
  if (value == nullptr || !g_variant_is_of_type(value, G_VARIANT_TYPE("(ddd)"))) {
    return nullptr;
  }
  double r, g, b;
  g_variant_get(value, "(ddd)", &r, &g, &b);
  for (double v : {r, g, b}) {
    if (v < 0 || v > 1) return nullptr;
  }
  return argb_value(r, g, b);
}

// The GTK theme's accent: libadwaita-style themes name it accent_bg_color,
// older ones only have the selection colour. Null if the theme has neither.
static FlValue* theme_accent() {
  GtkStyleContext* context = gtk_widget_get_style_context(GTK_WIDGET(view));
  for (const char* name : {"accent_bg_color", "theme_selected_bg_color"}) {
    GdkRGBA color;
    if (gtk_style_context_lookup_color(context, name, &color)) {
      return argb_value(color.red, color.green, color.blue);
    }
  }
  return fl_value_new_null();
}

// Looks up the accent, portal first, and passes it to |done| with |data|.
typedef void (*AccentCallback)(FlValue* accent, gpointer data);

struct Lookup {
  AccentCallback done;
  gpointer data;
};

static void portal_read_cb(GObject* source, GAsyncResult* result,
                           gpointer user_data) {
  Lookup* lookup = static_cast<Lookup*>(user_data);
  g_autoptr(GVariant) reply =
      g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), result, nullptr);
  g_autoptr(GVariant) value =
      reply == nullptr ? nullptr : g_variant_get_child_value(reply, 0);
  g_autoptr(FlValue) accent = portal_accent(value);
  if (accent == nullptr) accent = theme_accent();
  lookup->done(accent, lookup->data);
  g_free(lookup);
}

static void lookup_accent(AccentCallback done, gpointer data) {
  if (bus == nullptr) {
    g_autoptr(FlValue) accent = theme_accent();
    done(accent, data);
    return;
  }
  Lookup* lookup = g_new(Lookup, 1);
  *lookup = {done, data};
  // Read rather than ReadOne, which older portals lack.
  g_dbus_connection_call(bus, kPortalName, kPortalPath, kSettings, "Read",
                         g_variant_new("(ss)", kNamespace, kKey), nullptr,
                         G_DBUS_CALL_FLAGS_NONE, 1000, nullptr, portal_read_cb,
                         lookup);
}

static void respond_cb(FlValue* accent, gpointer data) {
  g_autoptr(FlMethodCall) call = FL_METHOD_CALL(data);
  fl_method_call_respond_success(call, accent, nullptr);
}

static void send_cb(FlValue* accent, gpointer data) {
  fl_method_channel_invoke_method(channel, "accentChanged", accent, nullptr,
                                  nullptr, nullptr);
}

static void changed() { lookup_accent(send_cb, nullptr); }

static void theme_changed_cb(GtkSettings* settings, GParamSpec* pspec,
                             gpointer data) {
  changed();
}

// GTK reads the user's gtk.css only at startup. Loads it again, over the copy
// GTK holds, so its colours apply as they are now.
static void reload_user_css() {
  GdkScreen* screen = gdk_screen_get_default();
  if (user_css != nullptr) {
    gtk_style_context_remove_provider_for_screen(
        screen, GTK_STYLE_PROVIDER(user_css));
    g_clear_object(&user_css);
  }
  g_autofree gchar* path = g_build_filename(g_get_user_config_dir(), "gtk-3.0",
                                            "gtk.css", nullptr);
  if (!g_file_test(path, G_FILE_TEST_EXISTS)) return;
  user_css = gtk_css_provider_new();
  g_autoptr(GError) error = nullptr;
  if (!gtk_css_provider_load_from_path(user_css, path, &error)) {
    g_warning("System accent: could not reload %s: %s", path, error->message);
    g_clear_object(&user_css);
    return;
  }
  gtk_style_context_add_provider_for_screen(
      screen, GTK_STYLE_PROVIDER(user_css),
      GTK_STYLE_PROVIDER_PRIORITY_USER + 1);
}

static gboolean css_reload_cb(gpointer data) {
  css_reload_source = 0;
  reload_user_css();
  changed();
  return G_SOURCE_REMOVE;
}

// Theming tools such as noctalia and matugen rewrite the CSS that gtk.css
// imports when the accent changes, without telling GTK. Waits for writes to
// settle, as they often touch several files.
static void css_changed_cb(GFileMonitor* monitor, GFile* file, GFile* other,
                           GFileMonitorEvent event, gpointer data) {
  g_autofree gchar* name = g_file_get_basename(other != nullptr ? other : file);
  if (name == nullptr || !g_str_has_suffix(name, ".css")) return;
  if (css_reload_source != 0) g_source_remove(css_reload_source);
  css_reload_source = g_timeout_add(250, css_reload_cb, nullptr);
}

static void setting_changed_cb(GDBusConnection* connection,
                               const gchar* sender, const gchar* path,
                               const gchar* interface, const gchar* signal,
                               GVariant* parameters, gpointer data) {
  const gchar* name_space = nullptr;
  const gchar* key = nullptr;
  g_variant_get(parameters, "(&s&sv)", &name_space, &key, nullptr);
  if (strcmp(name_space, kNamespace) == 0 && strcmp(key, kKey) == 0) changed();
}

static void method_call_cb(FlMethodChannel* method_channel, FlMethodCall* call,
                           gpointer data) {
  if (strcmp(fl_method_call_get_name(call), "getAccentColor") != 0) {
    fl_method_call_respond_not_implemented(call, nullptr);
    return;
  }
  lookup_accent(respond_cb, g_object_ref(call));
}

void system_accent_attach(FlView* flutter_view) {
  view = flutter_view;
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  channel = fl_method_channel_new(
      fl_engine_get_binary_messenger(fl_view_get_engine(view)),
      "stash/system_colors", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, method_call_cb, nullptr,
                                            nullptr);

  bus = g_bus_get_sync(G_BUS_TYPE_SESSION, nullptr, nullptr);
  if (bus != nullptr) {
    g_dbus_connection_signal_subscribe(
        bus, kPortalName, kSettings, "SettingChanged", kPortalPath, kNamespace,
        G_DBUS_SIGNAL_FLAGS_MATCH_ARG0_NAMESPACE, setting_changed_cb, nullptr,
        nullptr);
  }
  // A new GTK theme can bring a new accent.
  g_signal_connect(gtk_settings_get_default(), "notify::gtk-theme-name",
                   G_CALLBACK(theme_changed_cb), nullptr);
  g_autofree gchar* css_dir =
      g_build_filename(g_get_user_config_dir(), "gtk-3.0", nullptr);
  g_autoptr(GFile) css_dir_file = g_file_new_for_path(css_dir);
  css_monitor = g_file_monitor_directory(
      css_dir_file, G_FILE_MONITOR_WATCH_MOVES, nullptr, nullptr);
  if (css_monitor != nullptr) {
    g_signal_connect(css_monitor, "changed", G_CALLBACK(css_changed_cb),
                     nullptr);
  }
}
