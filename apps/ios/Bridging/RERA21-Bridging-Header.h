#ifndef RERA21_BRIDGING_HEADER_H
#define RERA21_BRIDGING_HEADER_H

#include <stdbool.h>
#include <stdint.h>

void rera21_ios_main(void);
void rera21_ios_deliver_picked_path(const char *path);
void rera21_ios_update_touch_insets(int32_t left, int32_t top, int32_t right, int32_t bottom);
void rera21_ios_set_hardware_input_present(bool present);
void rera21_ios_cursor_moved(double x, double y);
void rera21_ios_cursor_left(void);
void rera21_ios_cancel_pointer(void);
void rera21_ios_cancel_keys(void);
void rera21_ios_pointer_delta(double dx, double dy);
void rera21_ios_pointer_lock_changed(bool locked);
void rera21_ios_mouse_button(uint8_t button, bool pressed);
void rera21_ios_scroll(double dx, double dy, bool continuous);
void rera21_ios_pinch_zoom(double ratio, double x, double y);
void rera21_ios_modifiers(uint8_t flags);
void rera21_ios_key(uint32_t hid_usage, bool pressed);

#endif
