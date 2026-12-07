/* Send the requested key and modifier transitions on the probe's private Xvfb. */
#include <X11/Xlib.h>
#include <stdlib.h>
extern int XTestFakeKeyEvent(Display *, unsigned int, int, unsigned long);
int main(int argc, char **argv) {
    Display *d = XOpenDisplay(NULL);
    if (!d || argc < 2) return 1;
    for (int up = 0; up <= 1; up++) {
        for (int j = 1; j < argc; j++) {
            KeyCode key = XKeysymToKeycode(d, XStringToKeysym(argv[up ? argc-j : j]));
            if (!key || !XTestFakeKeyEvent(d, key, !up, CurrentTime)) return 2;
        }
    }
    XSync(d, False);
    XCloseDisplay(d);
    return 0;
}
