#include "include/fc_native_video_thumbnail/fc_native_video_thumbnail_plugin.h"

#include <flutter_linux/flutter_linux.h>
#include <gio/gio.h>
#include <gtk/gtk.h>

#include <mpv/client.h>

#include <algorithm>
#include <cstdio>
#include <cstring>

#include "fc_native_video_thumbnail_plugin_private.h"

#define FC_NATIVE_VIDEO_THUMBNAIL_PLUGIN(obj) \
  (G_TYPE_CHECK_INSTANCE_CAST((obj), fc_native_video_thumbnail_plugin_get_type(), \
                              FcNativeVideoThumbnailPlugin))

struct _FcNativeVideoThumbnailPlugin {
  GObject parent_instance;
};

G_DEFINE_TYPE(FcNativeVideoThumbnailPlugin, fc_native_video_thumbnail_plugin, g_object_get_type())

static const char* kErrorInvalidArgs = "InvalidArguments";
static const char* kErrorPluginError = "PluginError";

static FlMethodResponse* make_success_bool(bool value) {
  return FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(value)));
}

static FlMethodResponse* make_success_bytes(const uint8_t* data, size_t len) {
  g_autoptr(FlValue) result = fl_value_new_uint8_list(data, len);
  return FL_METHOD_RESPONSE(fl_method_success_response_new(result));
}

static FlMethodResponse* make_error(const char* code, const char* message) {
  return FL_METHOD_RESPONSE(fl_method_error_response_new(code, message, nullptr));
}

// For a broken or huge file. Files are local, so frames arrive well before.
static const gint64 kFrameTimeoutUs = 30 * G_USEC_PER_SEC;

static cairo_status_t append_png(void* closure, const unsigned char* data,
                                 unsigned int length) {
  g_byte_array_append(static_cast<GByteArray*>(closure), data, length);
  return CAIRO_STATUS_SUCCESS;
}

// Scales a frame down to fit |max_width| x |max_height| and encodes it as PNG.
// |data| is mpv's bgr0, which is cairo's RGB24 on little-endian machines.
static GByteArray* encode_frame(unsigned char* data, int width, int height,
                                int stride, int max_width, int max_height) {
  const double scale = std::min({1.0, static_cast<double>(max_width) / width,
                                 static_cast<double>(max_height) / height});
  const int thumb_width = std::max(1, static_cast<int>(width * scale + 0.5));
  const int thumb_height = std::max(1, static_cast<int>(height * scale + 0.5));

  cairo_surface_t* frame = cairo_image_surface_create_for_data(
      data, CAIRO_FORMAT_RGB24, width, height, stride);
  cairo_surface_t* thumb =
      cairo_image_surface_create(CAIRO_FORMAT_RGB24, thumb_width, thumb_height);
  cairo_t* cr = cairo_create(thumb);
  cairo_scale(cr, static_cast<double>(thumb_width) / width,
              static_cast<double>(thumb_height) / height);
  cairo_set_source_surface(cr, frame, 0, 0);
  // Without padding, the edges would blend with black.
  cairo_pattern_set_extend(cairo_get_source(cr), CAIRO_EXTEND_PAD);
  cairo_pattern_set_filter(cairo_get_source(cr), CAIRO_FILTER_GOOD);
  cairo_paint(cr);

  GByteArray* png = nullptr;
  if (cairo_status(cr) == CAIRO_STATUS_SUCCESS) {
    png = g_byte_array_new();
    if (cairo_surface_write_to_png_stream(thumb, append_png, png) !=
        CAIRO_STATUS_SUCCESS) {
      g_byte_array_unref(png);
      png = nullptr;
    }
  }
  cairo_destroy(cr);
  cairo_surface_destroy(thumb);
  cairo_surface_destroy(frame);
  return png;
}

static bool wait_for_frame(mpv_handle* mpv) {
  const gint64 deadline = g_get_monotonic_time() + kFrameTimeoutUs;
  while (true) {
    const gint64 left = deadline - g_get_monotonic_time();
    if (left <= 0) return false;
    switch (mpv_wait_event(mpv, static_cast<double>(left) / G_USEC_PER_SEC)
                ->event_id) {
      case MPV_EVENT_PLAYBACK_RESTART:
        return true;
      // Also for a playlist, whose entries could be anywhere.
      case MPV_EVENT_END_FILE:
      case MPV_EVENT_SHUTDOWN:
        return false;
      default:
        break;
    }
  }
}

static GByteArray* grab_frame(mpv_handle* mpv, int max_width, int max_height) {
  const char* command[] = {"screenshot-raw", "video", nullptr};
  mpv_node result;
  if (mpv_command_ret(mpv, command, &result) < 0) return nullptr;

  int64_t width = 0, height = 0, stride = 0;
  const char* format = "";
  mpv_byte_array* data = nullptr;
  if (result.format == MPV_FORMAT_NODE_MAP) {
    for (int i = 0; i < result.u.list->num; i++) {
      const char* key = result.u.list->keys[i];
      const mpv_node& value = result.u.list->values[i];
      if (value.format == MPV_FORMAT_INT64) {
        if (strcmp(key, "w") == 0) width = value.u.int64;
        if (strcmp(key, "h") == 0) height = value.u.int64;
        if (strcmp(key, "stride") == 0) stride = value.u.int64;
      } else if (value.format == MPV_FORMAT_STRING &&
                 strcmp(key, "format") == 0) {
        format = value.u.string;
      } else if (value.format == MPV_FORMAT_BYTE_ARRAY &&
                 strcmp(key, "data") == 0) {
        data = value.u.ba;
      }
    }
  }
  GByteArray* png = nullptr;
  if (data != nullptr && strcmp(format, "bgr0") == 0 && width > 0 &&
      height > 0 && stride >= width * 4 &&
      data->size >= static_cast<size_t>(stride * height)) {
    png = encode_frame(static_cast<unsigned char*>(data->data), width, height,
                       stride, max_width, max_height);
  }
  mpv_free_node_contents(&result);
  return png;
}

// The frame at |at_us|, or the first one, as PNG. Null if there is none.
static GByteArray* extract_thumbnail(const char* src_file, int max_width,
                                     int max_height, int64_t at_us) {
  // Needs LC_NUMERIC to be "C", which media_kit_libs_linux sets.
  mpv_handle* mpv = mpv_create();
  if (mpv == nullptr) return nullptr;
  const char* options[][2] = {
      {"vo", "null"}, {"ao", "null"},   {"aid", "no"},
      {"sid", "no"},  {"pause", "yes"}, {"hwdec", "no"},
      {"ytdl", "no"}, {"load-scripts", "no"},
  };
  for (const auto& option : options) {
    mpv_set_option_string(mpv, option[0], option[1]);
  }
  if (at_us > 0) {
    g_autofree gchar* start =
        g_strdup_printf("%" G_GINT64_FORMAT ".%06d", at_us / G_USEC_PER_SEC,
                        static_cast<int>(at_us % G_USEC_PER_SEC));
    mpv_set_option_string(mpv, "start", start);
  }
  GByteArray* png = nullptr;
  const char* load[] = {"loadfile", src_file, nullptr};
  if (mpv_initialize(mpv) >= 0 && mpv_command(mpv, load) >= 0 &&
      wait_for_frame(mpv)) {
    png = grab_frame(mpv, max_width, max_height);
  }
  mpv_terminate_destroy(mpv);
  return png;
}

static int parse_args(FlValue* args,
                      const char** src_file,
                      int* width,
                      int* height,
                      int64_t* at_us) {
  if (fl_value_get_type(args) != FL_VALUE_TYPE_MAP) {
    return -1;
  }

  FlValue* src = fl_value_lookup_string(args, "srcFile");
  if (!src || fl_value_get_type(src) != FL_VALUE_TYPE_STRING) {
    return -1;
  }
  *src_file = fl_value_get_string(src);

  FlValue* w = fl_value_lookup_string(args, "width");
  FlValue* h = fl_value_lookup_string(args, "height");
  if (!w || !h) return -1;

  if (fl_value_get_type(w) == FL_VALUE_TYPE_INT) {
    *width = (int)fl_value_get_int(w);
  } else if (fl_value_get_type(w) == FL_VALUE_TYPE_FLOAT) {
    *width = (int)fl_value_get_float(w);
  } else {
    return -1;
  }

  if (fl_value_get_type(h) == FL_VALUE_TYPE_INT) {
    *height = (int)fl_value_get_int(h);
  } else if (fl_value_get_type(h) == FL_VALUE_TYPE_FLOAT) {
    *height = (int)fl_value_get_float(h);
  } else {
    return -1;
  }

  if (*width <= 0 || *height <= 0) {
    return -1;
  }

  *at_us = -1;
  FlValue* at_us_val = fl_value_lookup_string(args, "atUs");
  if (at_us_val && fl_value_get_type(at_us_val) == FL_VALUE_TYPE_INT) {
    *at_us = fl_value_get_int(at_us_val);
  }

  return 0;
}

typedef struct {
  FlMethodCall* method_call;
  char* src_file;
  char* dest_file;
  int width;
  int height;
  int64_t at_us;
} SaveToFileTaskData;

typedef struct {
  FlMethodCall* method_call;
  char* src_file;
  int width;
  int height;
  int64_t at_us;
} SaveToBytesTaskData;

static void free_save_to_file_task_data(gpointer data) {
  SaveToFileTaskData* task_data = (SaveToFileTaskData*)data;
  if (task_data->method_call) g_object_unref(task_data->method_call);
  g_free(task_data->src_file);
  g_free(task_data->dest_file);
  g_free(task_data);
}

static void free_save_to_bytes_task_data(gpointer data) {
  SaveToBytesTaskData* task_data = (SaveToBytesTaskData*)data;
  if (task_data->method_call) g_object_unref(task_data->method_call);
  g_free(task_data->src_file);
  g_free(task_data);
}

static void save_to_file_thread_func(GTask* task,
                                      gpointer source_object,
                                      gpointer task_data,
                                      GCancellable* cancellable) {
  SaveToFileTaskData* data = (SaveToFileTaskData*)task_data;

  g_autoptr(GByteArray) png = extract_thumbnail(data->src_file, data->width, data->height, data->at_us);

  FlMethodResponse* response;
  if (png == nullptr) {
    response = make_error(kErrorPluginError, "Failed to extract thumbnail.");
  } else {
    FILE* f = fopen(data->dest_file, "wb");
    if (!f) {
      response = make_error(kErrorPluginError, "Failed to open destination file.");
    } else {
      size_t written = fwrite(png->data, 1, png->len, f);
      fclose(f);
      if (written != png->len) {
        response = make_error(kErrorPluginError, "Failed to write thumbnail to file.");
      } else {
        response = make_success_bool(true);
      }
    }
  }

  g_task_return_pointer(task, response, nullptr);
}

static void save_to_bytes_thread_func(GTask* task,
                                       gpointer source_object,
                                       gpointer task_data,
                                       GCancellable* cancellable) {
  SaveToBytesTaskData* data = (SaveToBytesTaskData*)task_data;

  g_autoptr(GByteArray) png = extract_thumbnail(data->src_file, data->width, data->height, data->at_us);

  FlMethodResponse* response;
  if (png == nullptr) {
    response = make_error(kErrorPluginError, "Failed to extract thumbnail.");
  } else {
    response = make_success_bytes(png->data, png->len);
  }

  g_task_return_pointer(task, response, nullptr);
}

static void on_save_to_file_ready(GObject* source, GAsyncResult* result, gpointer user_data) {
  GTask* task = G_TASK(result);
  SaveToFileTaskData* data = (SaveToFileTaskData*)g_task_get_task_data(task);
  g_autoptr(GError) error = nullptr;
  FlMethodResponse* response = (FlMethodResponse*)g_task_propagate_pointer(task, &error);
  if (response) {
    fl_method_call_respond(data->method_call, response, nullptr);
    g_object_unref(response);
  }
}

static void on_save_to_bytes_ready(GObject* source, GAsyncResult* result, gpointer user_data) {
  GTask* task = G_TASK(result);
  SaveToBytesTaskData* data = (SaveToBytesTaskData*)g_task_get_task_data(task);
  g_autoptr(GError) error = nullptr;
  FlMethodResponse* response = (FlMethodResponse*)g_task_propagate_pointer(task, &error);
  if (response) {
    fl_method_call_respond(data->method_call, response, nullptr);
    g_object_unref(response);
  }
}

void save_thumbnail_to_file(FlMethodCall* method_call) {
  FlValue* args = fl_method_call_get_args(method_call);

  const char* src_file = nullptr;
  int width = 0, height = 0;
  int64_t at_us = -1;

  if (parse_args(args, &src_file, &width, &height, &at_us) < 0) {
    g_autoptr(FlMethodResponse) response = make_error(kErrorInvalidArgs, "Missing or invalid arguments.");
    fl_method_call_respond(method_call, response, nullptr);
    return;
  }

  FlValue* dest = fl_value_lookup_string(args, "destFile");
  if (!dest || fl_value_get_type(dest) != FL_VALUE_TYPE_STRING) {
    g_autoptr(FlMethodResponse) response = make_error(kErrorInvalidArgs, "Missing required argument: destFile.");
    fl_method_call_respond(method_call, response, nullptr);
    return;
  }
  const char* dest_file = fl_value_get_string(dest);

  SaveToFileTaskData* task_data = g_new0(SaveToFileTaskData, 1);
  task_data->method_call = (FlMethodCall*)g_object_ref(method_call);
  task_data->src_file = g_strdup(src_file);
  task_data->dest_file = g_strdup(dest_file);
  task_data->width = width;
  task_data->height = height;
  task_data->at_us = at_us;

  GTask* task = g_task_new(nullptr, nullptr, on_save_to_file_ready, nullptr);
  g_task_set_task_data(task, task_data, free_save_to_file_task_data);
  g_task_run_in_thread(task, save_to_file_thread_func);
  g_object_unref(task);
}

void save_thumbnail_to_bytes(FlMethodCall* method_call) {
  FlValue* args = fl_method_call_get_args(method_call);

  const char* src_file = nullptr;
  int width = 0, height = 0;
  int64_t at_us = -1;

  if (parse_args(args, &src_file, &width, &height, &at_us) < 0) {
    g_autoptr(FlMethodResponse) response = make_error(kErrorInvalidArgs, "Missing or invalid arguments.");
    fl_method_call_respond(method_call, response, nullptr);
    return;
  }

  SaveToBytesTaskData* task_data = g_new0(SaveToBytesTaskData, 1);
  task_data->method_call = (FlMethodCall*)g_object_ref(method_call);
  task_data->src_file = g_strdup(src_file);
  task_data->width = width;
  task_data->height = height;
  task_data->at_us = at_us;

  GTask* task = g_task_new(nullptr, nullptr, on_save_to_bytes_ready, nullptr);
  g_task_set_task_data(task, task_data, free_save_to_bytes_task_data);
  g_task_run_in_thread(task, save_to_bytes_thread_func);
  g_object_unref(task);
}

static void fc_native_video_thumbnail_plugin_handle_method_call(
    FcNativeVideoThumbnailPlugin* self,
    FlMethodCall* method_call) {
  const gchar* method = fl_method_call_get_name(method_call);

  if (strcmp(method, "saveThumbnailToFile") == 0) {
    save_thumbnail_to_file(method_call);
  } else if (strcmp(method, "saveThumbnailToBytes") == 0) {
    save_thumbnail_to_bytes(method_call);
  } else {
    g_autoptr(FlMethodResponse) response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
    fl_method_call_respond(method_call, response, nullptr);
  }
}

static void fc_native_video_thumbnail_plugin_dispose(GObject* object) {
  G_OBJECT_CLASS(fc_native_video_thumbnail_plugin_parent_class)->dispose(object);
}

static void fc_native_video_thumbnail_plugin_class_init(FcNativeVideoThumbnailPluginClass* klass) {
  G_OBJECT_CLASS(klass)->dispose = fc_native_video_thumbnail_plugin_dispose;
}

static void fc_native_video_thumbnail_plugin_init(FcNativeVideoThumbnailPlugin* self) {}

static void method_call_cb(FlMethodChannel* channel, FlMethodCall* method_call,
                           gpointer user_data) {
  FcNativeVideoThumbnailPlugin* plugin = FC_NATIVE_VIDEO_THUMBNAIL_PLUGIN(user_data);
  fc_native_video_thumbnail_plugin_handle_method_call(plugin, method_call);
}

void fc_native_video_thumbnail_plugin_register_with_registrar(FlPluginRegistrar* registrar) {
  FcNativeVideoThumbnailPlugin* plugin = FC_NATIVE_VIDEO_THUMBNAIL_PLUGIN(
      g_object_new(fc_native_video_thumbnail_plugin_get_type(), nullptr));

  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  g_autoptr(FlMethodChannel) channel =
      fl_method_channel_new(fl_plugin_registrar_get_messenger(registrar),
                            "fc_native_video_thumbnail",
                            FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, method_call_cb,
                                            g_object_ref(plugin),
                                            g_object_unref);

  g_object_unref(plugin);
}
