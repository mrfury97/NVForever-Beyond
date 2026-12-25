#import <GameController/GameController.h>
#import <UIKit/UIKit.h>
#include <stdint.h>

// [documented: Apple SDK GCController.h, GCExtendedGamepad.h] Controllers with the extended
// profile (Xbox, PlayStation, MFi) on UIKit, polled from Bevy's main thread.
// Layout mirrored by Sample in gamepad.rs. Digital inputs use pressed; only the
// two triggers retain their analog values. Sending a snapshot keeps the FFI synchronous.
typedef struct {
    float buttons[16];
    float axes[4];
} Sample;

bool nvf_apple_poll_pads(void *context,
                       void (*receive)(void *, uintptr_t, const char *, const Sample *)) {
    if (UIApplication.sharedApplication.applicationState != UIApplicationStateActive) {
        return false;
    }
    @autoreleasepool {
        for (GCController *controller in GCController.controllers) {
            GCExtendedGamepad *p = controller.extendedGamepad;
            if (!p) continue;
            Sample sample = {
                .buttons = {
                    p.buttonA.pressed, p.buttonB.pressed, p.buttonX.pressed, p.buttonY.pressed,
                    p.leftShoulder.pressed, p.rightShoulder.pressed,
                    p.leftTrigger.value, p.rightTrigger.value,
                    p.buttonOptions.pressed, p.buttonMenu.pressed,
                    p.leftThumbstickButton.pressed, p.rightThumbstickButton.pressed,
                    p.dpad.up.pressed, p.dpad.down.pressed, p.dpad.left.pressed, p.dpad.right.pressed,
                },
                .axes = {
                    p.leftThumbstick.xAxis.value, p.leftThumbstick.yAxis.value,
                    p.rightThumbstick.xAxis.value, p.rightThumbstick.yAxis.value,
                },
            };
            receive(context, (uintptr_t)(__bridge void *)controller,
                    (controller.vendorName ?: @"Game Controller").UTF8String, &sample);
        }
    }
    return true;
}
