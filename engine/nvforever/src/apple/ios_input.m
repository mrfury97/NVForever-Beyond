// [documented] Apple SDK GCKeyboardInput.h, GCMouseInput.h and UIViewController.h.
// Physical controls only; UIKit/winit still supplies text entry and touch events.
#import <GameController/GameController.h>
#import <UIKit/UIKit.h>
#import <objc/runtime.h>

typedef void (*InputSink)(unsigned kind, unsigned code, float x, float y);
static InputSink sink;
static BOOL capture;
static BOOL pointer_hidden;
static GCKeyboard *keyboard;
static GCMouse *mouse;

// Our wire codes, not Apple's key-code values: letters 'A'..'Z', digits '0'..'9', then
// 256 + the index in SPECIAL. Keep in sync with ios_input.rs.
static GCKeyCode LETTERS[26], DIGITS[10], SPECIAL[44];

// GCKeyCode values are extern constants, not compile-time ones: fill the tables once.
static void load_codes(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        GCKeyCode letters[] = {GCKeyCodeKeyA, GCKeyCodeKeyB, GCKeyCodeKeyC, GCKeyCodeKeyD,
            GCKeyCodeKeyE, GCKeyCodeKeyF, GCKeyCodeKeyG, GCKeyCodeKeyH, GCKeyCodeKeyI,
            GCKeyCodeKeyJ, GCKeyCodeKeyK, GCKeyCodeKeyL, GCKeyCodeKeyM, GCKeyCodeKeyN,
            GCKeyCodeKeyO, GCKeyCodeKeyP, GCKeyCodeKeyQ, GCKeyCodeKeyR, GCKeyCodeKeyS,
            GCKeyCodeKeyT, GCKeyCodeKeyU, GCKeyCodeKeyV, GCKeyCodeKeyW, GCKeyCodeKeyX,
            GCKeyCodeKeyY, GCKeyCodeKeyZ};
        GCKeyCode digits[] = {GCKeyCodeZero, GCKeyCodeOne, GCKeyCodeTwo, GCKeyCodeThree,
            GCKeyCodeFour, GCKeyCodeFive, GCKeyCodeSix, GCKeyCodeSeven, GCKeyCodeEight, GCKeyCodeNine};
        GCKeyCode special[] = {GCKeyCodeEscape, GCKeyCodeTab, GCKeyCodeSpacebar,
            GCKeyCodeReturnOrEnter, GCKeyCodeDeleteOrBackspace, GCKeyCodeLeftShift,
            GCKeyCodeRightShift, GCKeyCodeLeftControl, GCKeyCodeRightControl,
            GCKeyCodeLeftAlt, GCKeyCodeRightAlt, GCKeyCodeCapsLock, GCKeyCodeGraveAccentAndTilde,
            GCKeyCodeUpArrow, GCKeyCodeDownArrow, GCKeyCodeLeftArrow, GCKeyCodeRightArrow,
            GCKeyCodeF1, GCKeyCodeF2, GCKeyCodeF3, GCKeyCodeF4, GCKeyCodeF5, GCKeyCodeF6,
            GCKeyCodeF7, GCKeyCodeF8, GCKeyCodeF9, GCKeyCodeF10, GCKeyCodeF11, GCKeyCodeF12,
            GCKeyCodeHyphen, GCKeyCodeEqualSign, GCKeyCodeOpenBracket, GCKeyCodeCloseBracket,
            GCKeyCodeBackslash, GCKeyCodeSemicolon, GCKeyCodeQuote, GCKeyCodeComma,
            GCKeyCodePeriod, GCKeyCodeSlash, GCKeyCodeHome, GCKeyCodeEnd,
            GCKeyCodePageUp, GCKeyCodePageDown, GCKeyCodeDeleteForward};
        _Static_assert(sizeof(letters) == sizeof(LETTERS) && sizeof(digits) == sizeof(DIGITS)
            && sizeof(special) == sizeof(SPECIAL), "key tables");
        memcpy(LETTERS, letters, sizeof(letters));
        memcpy(DIGITS, digits, sizeof(digits));
        memcpy(SPECIAL, special, sizeof(special));
    });
}
#define COUNT(a) (sizeof(a) / sizeof((a)[0]))

static unsigned key_code(GCKeyCode code) {
    load_codes();
    for (unsigned i = 0; i < COUNT(LETTERS); ++i) if (code == LETTERS[i]) return 'A' + i;
    for (unsigned i = 0; i < COUNT(DIGITS); ++i) if (code == DIGITS[i]) return '0' + i;
    for (unsigned i = 0; i < COUNT(SPECIAL); ++i) if (code == SPECIAL[i]) return 256 + i;
    return 0;
}

static void send_if_held(GCKeyCode code) {
    if ([keyboard.keyboardInput buttonForKeyCode:code].isPressed) sink(0, key_code(code), 1, 0);
}

static BOOL wants_lock(id object, SEL command) { return capture; }

// Hides the system pointer over the game while the game hides its cursor (bevy's
// CursorOptions.visible; winit ignores it on iOS). Pointer lock hides it too, but UIKit
// grants the lock only to a full-screen scene [documented: UIViewController.h,
// prefersPointerLocked], which a windowed iPad app is not.
@interface NVFPointerObserver : NSObject <UIPointerInteractionDelegate>
- (void)hover:(UIHoverGestureRecognizer *)recognizer;
@end
@implementation NVFPointerObserver
- (UIPointerStyle *)pointerInteraction:(UIPointerInteraction *)interaction styleForRegion:(UIPointerRegion *)region {
    return pointer_hidden ? [UIPointerStyle hiddenPointerStyle] : nil;
}
- (void)hover:(UIHoverGestureRecognizer *)recognizer {
    if (!capture && recognizer.state != UIGestureRecognizerStateEnded) {
        CGPoint p = [recognizer locationInView:recognizer.view];
        sink(3, 0, p.x, p.y);
    }
}
@end

// Called only on Bevy's main thread. GC callbacks use the main queue too.
void nvf_ios_input_poll(InputSink callback, BOOL locked, BOOL hide_pointer) {
    sink = callback;
    static id resign_observer;
    if (!resign_observer) {
        resign_observer = [NSNotificationCenter.defaultCenter addObserverForName:UIApplicationWillResignActiveNotification
            object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) { sink(4, 0, 0, 0); }];
        [NSNotificationCenter.defaultCenter addObserverForName:UIPointerLockStateDidChangeNotification
            object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) {
                UIScene *scene = note.userInfo[UIPointerLockStateSceneUserInfoKey];
                NSLog(@"NVForever pointer lock: %@", scene.pointerLockState.isLocked ? @"locked" : @"unlocked");
            }];
    }
    GCKeyboard *next_keyboard = GCKeyboard.coalescedKeyboard;
    GCMouse *next_mouse = GCMouse.current ?: GCMouse.mice.firstObject;
    if (next_keyboard != keyboard || next_mouse != mouse) sink(4, 0, 0, 0);
    if (next_keyboard != keyboard) {
        keyboard.keyboardInput.keyChangedHandler = nil;
        keyboard = next_keyboard;
        keyboard.handlerQueue = dispatch_get_main_queue();
        keyboard.keyboardInput.keyChangedHandler = ^(GCKeyboardInput *input,
                GCDeviceButtonInput *button, GCKeyCode key, BOOL pressed) {
            unsigned code = key_code(key);
            if (code) sink(0, code, pressed, 0);
        };
        NSLog(@"NVForever physical keyboard: %@", keyboard ? @"connected" : @"disconnected");
    }
    if (next_mouse != mouse) {
        mouse.mouseInput.mouseMovedHandler = nil;
        mouse.mouseInput.leftButton.pressedChangedHandler = nil;
        mouse.mouseInput.rightButton.pressedChangedHandler = nil;
        mouse.mouseInput.middleButton.pressedChangedHandler = nil;
        mouse.mouseInput.scroll.valueChangedHandler = nil;
        mouse = next_mouse;
        mouse.handlerQueue = dispatch_get_main_queue();
        mouse.mouseInput.mouseMovedHandler = ^(GCMouseInput *input, float x, float y) {
            if (capture) sink(2, 0, x, -y);
        };
        mouse.mouseInput.leftButton.pressedChangedHandler = ^(GCControllerButtonInput *b, float v, BOOL pressed) { sink(1, 0, pressed, 0); };
        mouse.mouseInput.rightButton.pressedChangedHandler = ^(GCControllerButtonInput *b, float v, BOOL pressed) { sink(1, 1, pressed, 0); };
        mouse.mouseInput.middleButton.pressedChangedHandler = ^(GCControllerButtonInput *b, float v, BOOL pressed) { sink(1, 2, pressed, 0); };
        mouse.mouseInput.scroll.valueChangedHandler = ^(GCControllerDirectionPad *pad, float x, float y) { sink(5, 0, x, y); };
        NSLog(@"NVForever physical mouse: %@", mouse ? @"connected" : @"disconnected");
    }
    UIWindow *window = nil;
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class]) continue;
        for (UIWindow *candidate in ((UIWindowScene *)scene).windows)
            if (candidate.isKeyWindow) window = candidate;
    }
    UIViewController *controller = window.rootViewController;
    static __weak UIView *observed;
    static NVFPointerObserver *observer;
    static UIPointerInteraction *pointer;
    if (controller && observed != controller.view) {
        observer = [NVFPointerObserver new];
        [controller.view addGestureRecognizer:[[UIHoverGestureRecognizer alloc] initWithTarget:observer action:@selector(hover:)]];
        pointer = [[UIPointerInteraction alloc] initWithDelegate:observer];
        [controller.view addInteraction:pointer];
        // Add only to winit's application controller, never UIKit's base class. This
        // relies on winit not defining prefersPointerLocked itself; say so if it ever does.
        SEL locked_sel = @selector(prefersPointerLocked);
        if (!class_addMethod(controller.class, locked_sel, (IMP)wants_lock,
                method_getTypeEncoding(class_getInstanceMethod(UIViewController.class, locked_sel)))
            && method_getImplementation(class_getInstanceMethod(controller.class, locked_sel)) != (IMP)wants_lock)
            NSLog(@"NVForever: %@ already defines prefersPointerLocked; mouse-look pointer lock is unavailable",
                NSStringFromClass(controller.class));
        observed = controller.view;
    }
    BOOL wanted = locked && UIApplication.sharedApplication.applicationState == UIApplicationStateActive;
    if (capture != wanted) {
        capture = wanted;
        [controller setNeedsUpdateOfPrefersPointerLocked];
    }
    if (pointer_hidden != hide_pointer) {
        pointer_hidden = hide_pointer;
        [pointer invalidate];
    }
}

// The keys and mouse buttons held right now, sent as presses: on regaining focus the game
// sees controls still held, which it released when the focus went (ios_input.rs).
void nvf_ios_input_send_held(void) {
    if (!sink) return;
    load_codes();
    for (unsigned i = 0; i < COUNT(LETTERS); ++i) send_if_held(LETTERS[i]);
    for (unsigned i = 0; i < COUNT(DIGITS); ++i) send_if_held(DIGITS[i]);
    for (unsigned i = 0; i < COUNT(SPECIAL); ++i) send_if_held(SPECIAL[i]);
    GCMouseInput *buttons = mouse.mouseInput;
    if (buttons.leftButton.isPressed) sink(1, 0, 1, 0);
    if (buttons.rightButton.isPressed) sink(1, 1, 1, 0);
    if (buttons.middleButton.isPressed) sink(1, 2, 1, 0);
}
