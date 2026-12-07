#define _POSIX_C_SOURCE 200809L
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <string.h>

extern Bool XTestFakeKeyEvent(Display *, unsigned int, Bool, unsigned long);
extern Bool XTestFakeButtonEvent(Display *, unsigned int, Bool, unsigned long);
extern Bool XTestFakeMotionEvent(Display *, int, int, int, unsigned long);
static Display *d;
static Window w;
static void wait_ms(long ms) { nanosleep(&(struct timespec){0,ms*1000000L},NULL); }
static void stroke(KeySym k, Bool down) {
    KeyCode c=XKeysymToKeycode(d,k);
    if (!c || !XTestFakeKeyEvent(d,c,down,0)) exit(2);
}
static void key(KeySym k) {
    stroke(k,True); stroke(k,False); XSync(d,False); wait_ms(40);
}
static void move(int x,int y) {
    Window child; int rx,ry;
    if (!XTranslateCoordinates(d,w,DefaultRootWindow(d),x,y,&rx,&ry,&child) ||
        !XTestFakeMotionEvent(d,DefaultScreen(d),rx,ry,0)) exit(2);
    XSync(d,False);
}
static void painted(int x,int y,unsigned long expected) {
    unsigned long pixel=0;
    for(int i=0;i<120;i++) {
        XImage *im=XGetImage(d,w,x,y,1,1,AllPlanes,ZPixmap);
        if(!im) exit(2);
        pixel=XGetPixel(im,0,0)&0xffffff; XDestroyImage(im);
        if(pixel==expected) return;
        wait_ms(25);
    }
    fprintf(stderr,"pixel (%d,%d) = %06lx; expected %06lx\n",x,y,pixel,expected); exit(3);
}
static void snap(void) {key(XK_F4);}
static void panel(void) {
    stroke(XK_Control_L,True); stroke(XK_Shift_L,True); key(XK_m);
    stroke(XK_Shift_L,False); stroke(XK_Control_L,False);
    painted(186,105,0x2fa578); snap();
}
int main(int argc,char **argv) {
    if((argc!=2 && argc!=3) || !(d=XOpenDisplay(NULL))) return 1;
    w=strtoul(argv[1],NULL,0);
    XSetInputFocus(d,w,RevertToParent,CurrentTime); XSync(d,False);
    if(argc==3) {
        if(!strncmp(argv[2],"scroll-",7)) {
            const char *cmd=argv[2]+7;
            if(!strcmp(cmd,"band")) {
                XImage *im=XGetImage(d,w,170,40,1,60,AllPlanes,ZPixmap);
                if(!im) return 2;
                int first=-1,end=-1;
                for(int y=0;y<60;y++) if((XGetPixel(im,0,y)&0xffffff)==0x497ab2) {
                    if(first<0) first=y;
                    else if(end!=y) return 3;
                    end=y+1;
                }
                XDestroyImage(im);
                printf("%d %d\n",first,end);
            } else if(!strcmp(cmd,"refocus")) {
                stroke(XK_Control_L,True); stroke(XK_Shift_L,True); key(XK_m);
                stroke(XK_Shift_L,False); stroke(XK_Control_L,False);
            } else {
                KeySym sym=XStringToKeysym(cmd);
                if(sym==NoSymbol) return 2;
                key(sym);
            }
            XCloseDisplay(d); return 0;
        }
        if(!strcmp(argv[2],"overlap")) {
            painted(260,180,0x282c34);
            move(24,26);
            painted(150,90,0x353a42); // Second tooltip row, not the first.
            move(98,88);
            if (!XTestFakeButtonEvent(d,1,True,0) || !XTestFakeButtonEvent(d,1,False,0)) return 2;
            XSync(d,False); wait_ms(60); key(XK_F12); XCloseDisplay(d); return 0;
        }
        painted(160,95,0xb2cf85); // The published diagnostic's mounted list.
        if(!strcmp(argv[2],"panel")) key(XK_f);
        else if(!strcmp(argv[2],"button") || !strcmp(argv[2],"remount")) {
            move(90,95);
            if (!XTestFakeButtonEvent(d,1,True,0)) return 2;
            XSync(d,False);
            if (!strcmp(argv[2],"remount")) painted(160,95,0xc4e099);
            if (!XTestFakeButtonEvent(d,1,False,0)) return 2;
            XSync(d,False); wait_ms(60);
        }
        else if(!strcmp(argv[2],"hover")) {
            move(12,12); painted(90,43,0x75a4c6);
            move(90,43);
            if (!XTestFakeButtonEvent(d,1,True,0) || !XTestFakeButtonEvent(d,1,False,0)) return 2;
            XSync(d,False); wait_ms(60); key(XK_BackSpace);
        } else return 2;
        key(XK_F12); XCloseDisplay(d); return 0;
    }
    painted(24,24,0xff4433); snap();
    move(24,24); wait_ms(40); move(248,24); wait_ms(320); painted(180,46,0xffffff); snap();
    move(24,24); painted(180,46,0x2fa578); snap();
    move(40,24); snap(); // Eight pixels past the marker, outside its target.
    move(120,46); snap(); // Inside a tooltip child, outside the margin.
    move(248,24); painted(180,46,0xffffff); snap();
    key(XK_F2); snap(); panel(); key(XK_End); snap(); key(XK_Return); snap();
    key(XK_BackSpace); snap(); panel(); key(XK_p); snap(); key(XK_Escape); snap();
    panel(); move(212,103);
    if (!XTestFakeButtonEvent(d,1,True,0) || !XTestFakeButtonEvent(d,1,False,0)) return 2;
    XSync(d,False); painted(186,105,0xffffff); snap(); key(XK_F12);
    XCloseDisplay(d); return 0;
}
