#include "window_chrome.h"

#include <cstring>
#ifdef GDK_WINDOWING_X11
#include <gdk/gdkx.h>
#endif

// One window per process, so the state is file-wide.
static GtkWindow* window = nullptr;
// The GTK header bar, hidden while the app draws its own. Null when the
// window manager draws the frame instead (X11 outside GNOME).
static GtkWidget* header_bar = nullptr;
static FlMethodChannel* channel = nullptr;
// Wayland only starts a move or resize from the press that began it, and the
// channel call arrives after that press has been handled.
static GdkEvent* last_press = nullptr;
// Closing hides the window instead, while stash runs in the tray.
static gboolean hide_on_close = FALSE;
// When the window last lost focus, in g_get_monotonic_time() microseconds.
// Clicking the tray takes focus first, so a click just after this means the
// window was in front.
static gint64 deactivated_at = 0;
static const gint64 kClickGraceUs = 600 * 1000;


static const struct {
  const char* name;
  GdkWindowEdge edge;
} kResizeEdges[] = {
    {"top", GDK_WINDOW_EDGE_NORTH},
    {"bottom", GDK_WINDOW_EDGE_SOUTH},
    {"left", GDK_WINDOW_EDGE_WEST},
    {"right", GDK_WINDOW_EDGE_EAST},
    {"topLeft", GDK_WINDOW_EDGE_NORTH_WEST},
    {"topRight", GDK_WINDOW_EDGE_NORTH_EAST},
    {"bottomLeft", GDK_WINDOW_EDGE_SOUTH_WEST},
    {"bottomRight", GDK_WINDOW_EDGE_SOUTH_EAST},
};

static void on_gdk_event(GdkEvent* event, gpointer data) {
  if (event->type == GDK_BUTTON_PRESS) {
    g_clear_pointer(&last_press, gdk_event_free);
    last_press = gdk_event_copy(event);
  }
  gtk_main_do_event(event);
}

static GdkWindowState window_state() {
  GdkWindow* gdk_window = gtk_widget_get_window(GTK_WIDGET(window));
  return gdk_window != nullptr ? gdk_window_get_state(gdk_window)
                               : static_cast<GdkWindowState>(0);
}

// The tray icon's click: hides the window if it was in front, else shows it,
// also when it's open behind others.
static void toggle_window() {
  const gboolean shown =
      gtk_widget_get_visible(GTK_WIDGET(window)) &&
      (window_state() & GDK_WINDOW_STATE_ICONIFIED) == 0;
  const gboolean in_front =
      gtk_window_is_active(window) ||
      g_get_monotonic_time() - deactivated_at < kClickGraceUs;
  if (shown && in_front) {
    gtk_widget_hide(GTK_WIDGET(window));
  } else {
    gtk_widget_show(GTK_WIDGET(window));
    gtk_window_present(window);
  }
}

static FlValue* info_value() {
  FlValue* info = fl_value_new_map();
  fl_value_set_string_take(info, "supported", fl_value_new_bool(TRUE));
  // With client-side decorations GTK keeps the resize edges; without them
  // (undecorated on X11) the app draws all of them.
  FlValue* edges = fl_value_new_list();
  if (header_bar == nullptr) {
    for (const auto& edge : kResizeEdges) {
      fl_value_append_take(edges, fl_value_new_string(edge.name));
    }
  }
  fl_value_set_string_take(info, "resizeEdges", edges);
  g_autofree gchar* layout = nullptr;
  g_object_get(gtk_settings_get_default(), "gtk-decoration-layout", &layout,
               nullptr);
  fl_value_set_string_take(info, "buttonLayout",
                           fl_value_new_string(layout != nullptr ? layout : ""));
  const GdkWindowState state = window_state();
  fl_value_set_string_take(
      info, "maximized",
      fl_value_new_bool((state & GDK_WINDOW_STATE_MAXIMIZED) != 0));
  fl_value_set_string_take(
      info, "fullscreen",
      fl_value_new_bool((state & GDK_WINDOW_STATE_FULLSCREEN) != 0));
  fl_value_set_string_take(
      info, "visible", fl_value_new_bool(gtk_widget_get_visible(GTK_WIDGET(window))));
  return info;
}

static void set_custom_frame(gboolean on) {
  if (header_bar != nullptr) {
    // Hiding the header bar keeps the client-side frame: shadow, resize
    // edges and tiling all stay with GTK.
    gtk_widget_set_visible(header_bar, !on);
  } else {
    gtk_window_set_decorated(window, !on);
  }
}

static void start_resize(const gchar* name) {
  if (last_press == nullptr) return;
  for (const auto& edge : kResizeEdges) {
    if (strcmp(edge.name, name) == 0) {
      const GdkEventButton* press = &last_press->button;
      gtk_window_begin_resize_drag(window, edge.edge, press->button,
                                   press->x_root, press->y_root, press->time);
      return;
    }
  }
}

static void method_call_cb(FlMethodChannel* method_channel, FlMethodCall* call,
                           gpointer data) {
  const gchar* method = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  g_autoptr(FlValue) result = nullptr;
  if (strcmp(method, "getInfo") == 0) {
    result = info_value();
  } else if (strcmp(method, "setCustomFrame") == 0) {
    set_custom_frame(fl_value_get_type(args) == FL_VALUE_TYPE_BOOL &&
                     fl_value_get_bool(args));
  } else if (strcmp(method, "startDrag") == 0) {
    if (last_press != nullptr) {
      const GdkEventButton* press = &last_press->button;
      gtk_window_begin_move_drag(window, press->button, press->x_root,
                                 press->y_root, press->time);
    }
  } else if (strcmp(method, "startResize") == 0) {
    if (fl_value_get_type(args) == FL_VALUE_TYPE_STRING) {
      start_resize(fl_value_get_string(args));
    }
  } else if (strcmp(method, "minimize") == 0) {
    gtk_window_iconify(window);
  } else if (strcmp(method, "toggleMaximize") == 0) {
    if (gtk_window_is_maximized(window)) {
      gtk_window_unmaximize(window);
    } else {
      gtk_window_maximize(window);
    }
  } else if (strcmp(method, "close") == 0) {
    // Goes through delete-event, like the window manager's close.
    gtk_window_close(window);
  } else if (strcmp(method, "setHideOnClose") == 0) {
    hide_on_close = fl_value_get_type(args) == FL_VALUE_TYPE_BOOL &&
                    fl_value_get_bool(args);
  } else if (strcmp(method, "show") == 0) {
    gtk_widget_show(GTK_WIDGET(window));
    gtk_window_present(window);
  } else if (strcmp(method, "toggle") == 0) {
    toggle_window();
  } else if (strcmp(method, "hide") == 0) {
    gtk_widget_hide(GTK_WIDGET(window));
  } else if (strcmp(method, "quit") == 0) {
    hide_on_close = FALSE;
    gtk_window_close(window);
  } else if (strcmp(method, "showWindowMenu") == 0) {
    GdkWindow* gdk_window = gtk_widget_get_window(GTK_WIDGET(window));
    if (gdk_window != nullptr && last_press != nullptr) {
      gdk_window_show_window_menu(gdk_window, last_press);
    }
  } else {
    fl_method_call_respond_not_implemented(call, nullptr);
    return;
  }
  fl_method_call_respond_success(call, result, nullptr);
}

static gboolean window_state_cb(GtkWidget* widget, GdkEventWindowState* event,
                                gpointer data) {
  const GdkWindowState changed = event->changed_mask;
  if ((changed & (GDK_WINDOW_STATE_MAXIMIZED | GDK_WINDOW_STATE_FULLSCREEN |
                  GDK_WINDOW_STATE_FOCUSED)) == 0 ||
      channel == nullptr) {
    return FALSE;
  }
  const GdkWindowState state = event->new_window_state;
  FlValue* args = fl_value_new_map();
  fl_value_set_string_take(
      args, "maximized",
      fl_value_new_bool((state & GDK_WINDOW_STATE_MAXIMIZED) != 0));
  fl_value_set_string_take(
      args, "fullscreen",
      fl_value_new_bool((state & GDK_WINDOW_STATE_FULLSCREEN) != 0));
  fl_value_set_string_take(
      args, "focused",
      fl_value_new_bool((state & GDK_WINDOW_STATE_FOCUSED) != 0));
  fl_method_channel_invoke_method(channel, "stateChanged", args, nullptr,
                                  nullptr, nullptr);
  fl_value_unref(args);
  return FALSE;
}

// Connected before Flutter's own handlers, so a hidden close never reaches
// them.
static gboolean delete_event_cb(GtkWidget* widget, GdkEvent* event,
                                gpointer data) {
  if (!hide_on_close) return FALSE;
  gtk_widget_hide(widget);
  return TRUE;
}

static void is_active_cb(GObject* object, GParamSpec* pspec, gpointer data) {
  if (!gtk_window_is_active(GTK_WINDOW(object))) {
    deactivated_at = g_get_monotonic_time();
  }
}

static void visibility_cb(GtkWidget* widget, gpointer data) {
  if (channel == nullptr) return;
  g_autoptr(FlValue) args = fl_value_new_map();
  fl_value_set_string_take(args, "visible",
                           fl_value_new_bool(gtk_widget_get_visible(widget)));
  fl_method_channel_invoke_method(channel, "stateChanged", args, nullptr,
                                  nullptr, nullptr);
}

static void decoration_layout_cb(GObject* settings, GParamSpec* pspec,
                                 gpointer data) {
  if (channel == nullptr) return;
  g_autoptr(FlValue) info = info_value();
  fl_method_channel_invoke_method(channel, "infoChanged", info, nullptr,
                                  nullptr, nullptr);
}

static void destroy_cb(GtkWidget* widget, gpointer data) {
  g_signal_handlers_disconnect_by_func(gtk_settings_get_default(),
                                       reinterpret_cast<gpointer>(decoration_layout_cb),
                                       nullptr);
  g_clear_object(&channel);
  g_clear_pointer(&last_press, gdk_event_free);
  window = nullptr;
  header_bar = nullptr;
}

void window_chrome_setup(GtkWindow* gtk_window) {
  window = gtk_window;

  // Use a header bar when running in GNOME as this is the common style used
  // by applications and is the setup most users will be using (e.g. Ubuntu
  // desktop).
  // If running on X and not using GNOME then just use a traditional title bar
  // in case the window manager does more exotic layout, e.g. tiling.
  // If running on Wayland assume the header bar will work (may need changing
  // if future cases occur).
  gboolean use_header_bar = TRUE;
#ifdef GDK_WINDOWING_X11
  GdkScreen* screen = gtk_window_get_screen(window);
  if (GDK_IS_X11_SCREEN(screen)) {
    const gchar* wm_name = gdk_x11_screen_get_window_manager_name(screen);
    if (g_strcmp0(wm_name, "GNOME Shell") != 0) {
      use_header_bar = FALSE;
    }
  }
#endif
  if (use_header_bar) {
    header_bar = gtk_header_bar_new();
    gtk_widget_show(header_bar);
    gtk_header_bar_set_title(GTK_HEADER_BAR(header_bar), "stash");
    gtk_header_bar_set_show_close_button(GTK_HEADER_BAR(header_bar), TRUE);
    gtk_window_set_titlebar(window, header_bar);
  } else {
    gtk_window_set_title(window, "stash");
  }

  gdk_event_handler_set(on_gdk_event, nullptr, nullptr);
  g_signal_connect(window, "window-state-event", G_CALLBACK(window_state_cb),
                   nullptr);
  g_signal_connect(gtk_settings_get_default(), "notify::gtk-decoration-layout",
                   G_CALLBACK(decoration_layout_cb), nullptr);
  g_signal_connect(window, "delete-event", G_CALLBACK(delete_event_cb),
                   nullptr);
  g_signal_connect(window, "notify::is-active", G_CALLBACK(is_active_cb),
                   nullptr);
  g_signal_connect(window, "show", G_CALLBACK(visibility_cb), nullptr);
  g_signal_connect(window, "hide", G_CALLBACK(visibility_cb), nullptr);
  g_signal_connect(window, "destroy", G_CALLBACK(destroy_cb), nullptr);
}

void window_chrome_attach(FlView* view) {
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  channel = fl_method_channel_new(
      fl_engine_get_binary_messenger(fl_view_get_engine(view)), "stash/window",
      FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, method_call_cb, nullptr,
                                            nullptr);
}
