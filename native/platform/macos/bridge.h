#ifndef DICTA_MACOS_BRIDGE_H
#define DICTA_MACOS_BRIDGE_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Status bar icon states */
enum {
    DICTA_MAC_ICON_IDLE = 0,
    DICTA_MAC_ICON_LISTENING = 1,
    DICTA_MAC_ICON_WORKING = 2,
    DICTA_MAC_ICON_PAUSED = 3,
    DICTA_MAC_ICON_WARNING = 4
};

/* Overlay error card actions */
enum {
    DICTA_MAC_OVERLAY_COPY = 1,
    DICTA_MAC_OVERLAY_RETRY = 2,
    DICTA_MAC_OVERLAY_DISMISS = 3
};

typedef struct {
    void *ctx;
    void (*on_hotkey)(void *ctx);
    void (*on_escape)(void *ctx);
    void (*on_wake)(void *ctx);
    void (*on_tick)(void *ctx);
    void (*on_menu_open)(void *ctx, void *menu_handle);
    void (*on_menu_action)(void *ctx, int32_t kind, int32_t index);
    void (*on_overlay_action)(void *ctx, int32_t action);
    void (*on_shortcut_captured)(void *ctx, uint16_t vk, uint8_t mods);
    void (*on_terminate)(void *ctx);
} DictaMacCallbacks;

bool dicta_macos_has_gui_session(void);
bool dicta_macos_preferred_spanish(void);

bool dicta_macos_init(const DictaMacCallbacks *callbacks);
void dicta_macos_run(void);
void dicta_macos_stop(void);
void dicta_macos_shutdown(void);

void dicta_macos_wake_main(void);
void dicta_macos_set_timer_active(bool active);

void dicta_macos_set_status_bar(int32_t state, const char *tooltip);
void dicta_macos_open_menu(void);
void dicta_macos_menu_add_item(
    void *menu_handle,
    const char *title,
    int32_t kind,
    int32_t index,
    bool checked,
    bool enabled
);
void dicta_macos_menu_add_separator(void *menu_handle);
void *dicta_macos_menu_add_submenu(void *menu_handle, const char *title);

bool dicta_macos_register_hotkey(uint16_t vk, uint8_t mods);
void dicta_macos_unregister_hotkey(void);
void dicta_macos_set_escape_tap(bool enabled);

void dicta_macos_overlay_hide(void);
void dicta_macos_overlay_listening(const float *levels); /* 9 elements */
void dicta_macos_overlay_processing(float phase);
void dicta_macos_overlay_success(void);
void dicta_macos_overlay_error(
    const char *message,
    bool has_text,
    const char *copy_label,
    const char *retry_label,
    const char *dismiss_label
);

int32_t dicta_macos_frontmost_pid(void);
bool dicta_macos_ax_trusted(bool prompt);
bool dicta_macos_modifiers_released(void);

bool dicta_macos_pasteboard_prepare(
    const char *utf8,
    void **out_snapshot,
    int64_t *out_change_count
);
bool dicta_macos_paste_cmd_v(void);
void dicta_macos_pasteboard_restore_if_unchanged(
    void *snapshot,
    int64_t expected_change_count
);
void dicta_macos_pasteboard_free_snapshot(void *snapshot);
bool dicta_macos_copy_text(const char *utf8);

void dicta_macos_open_url(const char *url);
void dicta_macos_open_shortcut_picker(
    const char *title,
    const char *prompt,
    const char *cancel_label
);

#ifdef __cplusplus
}
#endif

#endif /* DICTA_MACOS_BRIDGE_H */
