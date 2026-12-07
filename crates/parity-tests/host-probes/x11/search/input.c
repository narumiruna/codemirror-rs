#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern Bool XTestFakeKeyEvent(Display *, unsigned int, Bool, unsigned long);
extern Bool XTestFakeMotionEvent(Display *, int, int, int, unsigned long);
extern Bool XTestFakeButtonEvent(Display *, unsigned int, Bool, unsigned long);

int main(int argc, char **argv) {
    if (argc < 3) return 1;
    Display *d = XOpenDisplay(NULL);
    Window w = strtoul(argv[1], NULL, 0);
    if (!d || !w) return 2;
    if (!strcmp(argv[2], "pixels") || !strcmp(argv[2], "stock-pixels")) {
        int dy = !strcmp(argv[2], "stock-pixels") ? 5 : 1;
        XImage *im = XGetImage(d,w,12,54,82,128,AllPlanes,ZPixmap);
        if (!im) return 3;
        // Sample above the ink. Return actual color runs with their endpoints.
        for (int row=0; row<4; row++) {
            for (int x=0; x<82;) {
                unsigned long p=XGetPixel(im,x,row*32+dy)&0xffffff;
                int start=x++;
                while (x<82 && (XGetPixel(im,x,row*32+dy)&0xffffff)==p) x++;
                printf("%s%d:%06lx", start?",":"", start,p);
            }
            puts("");
        }
        XDestroyImage(im);
    } else if (argc == 5 && !strcmp(argv[2], "click")) {
        XTestFakeMotionEvent(d, -1, atoi(argv[3]), atoi(argv[4]), 0);
        XTestFakeButtonEvent(d, 1, True, 0);
        XTestFakeButtonEvent(d, 1, False, 0);
    } else {
        XSetInputFocus(d,w,RevertToParent,CurrentTime);
        for (int i=2; i<argc; i++) {
            int ctrl=!strncmp(argv[i],"ctrl-",5);
            KeyCode k=XKeysymToKeycode(d,XStringToKeysym(argv[i]+(ctrl?5:0)));
            if (!k) return 4;
            KeyCode mod=XKeysymToKeycode(d,XK_Control_L);
            if (ctrl) XTestFakeKeyEvent(d,mod,True,0);
            XTestFakeKeyEvent(d,k,True,0); XTestFakeKeyEvent(d,k,False,0);
            if (ctrl) XTestFakeKeyEvent(d,mod,False,0);
        }
    }
    XSync(d,False); XCloseDisplay(d); return 0;
}
