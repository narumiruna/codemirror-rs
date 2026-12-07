// Run only in the replay's private Xvfb. Measure the presented frame, not layout metadata.
#include <X11/Xlib.h>
#include <X11/Xutil.h>
extern Bool XTestFakeKeyEvent(Display *, unsigned int, Bool, unsigned long);
extern Bool XTestFakeMotionEvent(Display *, int, int, int, unsigned long);
extern Bool XTestFakeButtonEvent(Display *, unsigned int, Bool, unsigned long);
#include <X11/keysym.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <unistd.h>

static Display *d;
static Window w;
static XImage *frame(void) {
    XWindowAttributes a;
    if (!XGetWindowAttributes(d,w,&a)) exit(2);
    return XGetImage(d,w,0,0,a.width,a.height,AllPlanes,ZPixmap);
}
static unsigned long color(XImage *im,int x,int y) { return XGetPixel(im,x,y)&0xffffff; }
static void move(int x,int y) {
    Window child; int rx,ry;
    XTranslateCoordinates(d,w,DefaultRootWindow(d),x,y,&rx,&ry,&child);
    XTestFakeMotionEvent(d,-1,rx,ry,0); XSync(d,False);
}
static void key(KeySym sym,int shift) {
    if(shift) XTestFakeKeyEvent(d,XKeysymToKeycode(d,XK_Shift_L),True,0);
    XTestFakeKeyEvent(d,XKeysymToKeycode(d,sym),True,0);
    XTestFakeKeyEvent(d,XKeysymToKeycode(d,sym),False,0);
    if(shift) XTestFakeKeyEvent(d,XKeysymToKeycode(d,XK_Shift_L),False,0);
    XSync(d,False); usleep(120000);
}
struct Run {int left,right,y;};
static int underlines(struct Run out[3]) {
    XImage *im=frame(); int count=0;
    for(int y=0;y<im->height;y++) for(int x=0;x<im->width;x++) {
        int left=x;
        while(x<im->width && color(im,x,y)==0x154577) x++;
        if(x-left<14) continue;
        if(count<3) out[count]=(struct Run){left,x-1,y};
        count++;
    }
    XDestroyImage(im); return count;
}
static int matches(unsigned long rgb) {
    XImage *im=frame(); int n=0;
    for(int y=0;y<im->height;y++) for(int x=0;x<im->width;x++) n+=color(im,x,y)==rgb;
    XDestroyImage(im); return n;
}
static void wait_title(int visible) {
    for(int i=0;i<70;i++) {
        XImage *im=frame(); int ink=-1;
        // Locate the solid top padding, then follow its left edge. Only count
        // ink inside this rectangle, not the underlying documentation text.
        for(int y=0;y<im->height && ink<0;y++) for(int x=0;x<im->width;x++) {
            int left=x;
            while(x<im->width && color(im,x,y)==0xffffdc) x++;
            if(x-left<30) continue;
            ink=0;
            for(int row=y;row<im->height && color(im,left,row)==0xffffdc;row++) {
                for(int col=left;col<x;col++) {
                    unsigned long p=color(im,col,row);
                    ink+=((p>>16)<128 && ((p>>8)&255)<128 && (p&255)<128);
                }
            }
            break;
        }
        XDestroyImage(im);
        if(visible ? ink>20 : ink<0) return;
        usleep(50000);
    }
    fprintf(stderr,"title did not become %s (fill=%d)\n",visible?"visible":"hidden",matches(0xffffdc)); exit(3);
}
int main(int argc,char **argv) {
    if((argc!=2 && argc!=3) || !(d=XOpenDisplay(NULL))) return 2;
    w=strtoul(argv[1],NULL,0); struct Run r[3]; int n=0;
    XSetInputFocus(d,w,RevertToParent,CurrentTime); move(2,2);
    if(argc==3 && !strcmp(argv[2],"commands")) {
        for(int i=0;i<100 && matches(0xc83400)<4;i++) usleep(50000);
        key(XK_F1,0); key(XK_F12,0); key(XK_F4,0); key(XK_F5,0); key(XK_F6,0);
        XTestFakeKeyEvent(d,XKeysymToKeycode(d,XK_Alt_L),True,0); key(XK_f,1);
        XTestFakeKeyEvent(d,XKeysymToKeycode(d,XK_Alt_L),False,0);
        key(XK_F2,0); key(XK_Return,0); key(XK_F12,1); key(XK_Escape,0); key(XK_Escape,0);
        XTestFakeKeyEvent(d,XKeysymToKeycode(d,XK_Control_L),True,0);
        key(XK_space,1); key(XK_Down,1); key(XK_Down,1); key(XK_Up,1); key(XK_Up,1);
        XTestFakeKeyEvent(d,XKeysymToKeycode(d,XK_Control_L),False,0);
        key(XK_F10,0); XCloseDisplay(d); return 0;
    }
    for(int i=0;i<100 && (n=underlines(r))!=3;i++) usleep(50000);
    if(n!=3 || r[0].y>=r[1].y || r[1].y!=r[2].y || r[1].right+3>=r[2].left || abs(r[0].right-r[2].right)>2) {
        fprintf(stderr,"no aligned three-link grid: n=%d\n",n); return 2;
    }
    printf("grid top=%d..%d lower=%d..%d,%d..%d\n",r[0].left,r[0].right,r[1].left,r[1].right,r[2].left,r[2].right);
    move((r[1].right+r[2].left)/2,r[1].y-4);
    XTestFakeButtonEvent(d,1,True,0); XTestFakeButtonEvent(d,1,False,0); XSync(d,False);
    wait_title(0); move((r[2].left+r[2].right)/2,r[2].y-4);
    usleep(60000);
    if(matches(0xffffdc)>100) {fprintf(stderr,"title shown without dwell\n"); return 3;}
    wait_title(1);
    move(2,2); wait_title(0);
    key(XK_Tab,0); if(matches(0xd6ebff)<5) {fprintf(stderr,"missing keyboard focus\n"); return 3;}
    key(XK_Return,0); key(XK_Tab,0); key(XK_Tab,0); key(XK_Return,0);
    key(XK_Tab,1); key(XK_Return,0); key(XK_F12,0); XCloseDisplay(d);
    return 0;
}
