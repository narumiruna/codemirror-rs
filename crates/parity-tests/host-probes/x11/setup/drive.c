#define _POSIX_C_SOURCE 200809L
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

extern Bool XTestFakeKeyEvent(Display *,unsigned int,Bool,unsigned long);
extern Bool XTestFakeMotionEvent(Display *,int,int,int,unsigned long);
extern Bool XTestFakeButtonEvent(Display *,unsigned int,Bool,unsigned long);
static Display *display;
static Window window;
static unsigned frame;

static void pause_ms(int ms) { nanosleep(&(struct timespec){.tv_nsec=ms*1000000L},NULL); }
static void edge(KeySym sym,Bool down) {
    KeyCode code=XKeysymToKeycode(display,sym);
    if (!code || !XTestFakeKeyEvent(display,code,down,0)) exit(2);
}
static void key(KeySym sym,KeySym mod) {
    if(mod) edge(mod,True);
    edge(sym,True); edge(sym,False);
    if(mod) edge(mod,False);
    XSync(display,False);
}
static void click(int x,int y) {
    int rx,ry; Window child;
    if(!XTranslateCoordinates(display,window,DefaultRootWindow(display),x,y,&rx,&ry,&child) ||
        !XTestFakeMotionEvent(display,DefaultScreen(display),rx,ry,0) ||
        !XTestFakeButtonEvent(display,1,True,0) || !XTestFakeButtonEvent(display,1,False,0)) exit(2);
    XSync(display,False);
}
static unsigned long pixel(XImage *im,int x,int y) { return XGetPixel(im,x,y)&0xffffff; }
static XImage *presented(void) {
    for(int i=0;i<200;i++) {
        XImage *im=XGetImage(display,window,0,0,455,128,AllPlanes,ZPixmap);
        if(!im) exit(2);
        if(pixel(im,6,6)==0xc83400+frame) return im;
        if(i==199) fprintf(stderr,"marker=%06lx body=%06lx\n",XGetPixel(im,6,6),XGetPixel(im,450,58));
        XDestroyImage(im);
        if(i%10==0) {
            XEvent e={.xexpose={.type=Expose,.window=window,.width=455,.height=128}};
            XSendEvent(display,window,False,ExposureMask,&e); XFlush(display);
        }
        pause_ms(20);
    }
    fprintf(stderr,"missing setup frame %u\n",frame); exit(3);
}
static void sample(const char *name,int settle_ms) {
    pause_ms(settle_ms); key(XK_F4,0); frame++;
    XImage *im=presented();
    printf("%s pixels %06lx %06lx %06lx %06lx\n",name,pixel(im,450,58),pixel(im,30,58),pixel(im,235,88),pixel(im,235,120));
    XDestroyImage(im);
}
int main(int argc,char **argv) {
    if((argc!=2 && argc!=3) || !(display=XOpenDisplay(NULL)) || !(window=strtoul(argv[1],NULL,0))) return 1;
    XSetInputFocus(display,window,RevertToParent,CurrentTime);
    XDestroyImage(presented());
    if(argc==3) {
        click(130,48); key(XK_z,0); sample("go-typed",300);
        key(XK_Down,0); sample("go-down",0);
        key(XK_Return,0); sample("go-pick",300);
        key(XK_F12,0); XCloseDisplay(display); return 0;
    }
    sample("initial",0);
    click(350,48); sample("pointer",0);
    key(XK_a,0); sample("minimal-type",300);
    key(XK_space,XK_Control_L); sample("minimal-start",300);
    key(XK_F2,0); key(XK_space,XK_Control_L); sample("no-source",300);
    key(XK_9,XK_Shift_L); sample("pair",300);
    key(XK_z,XK_Control_L); sample("undo-pair",0);
    key(XK_F3,0); key(XK_a,0); sample("typed-open",300);
    key(XK_Down,0); sample("down",0);
    key(XK_period,0); sample("commit",300);
    key(XK_z,XK_Control_L); sample("undo",0);
    key(XK_y,XK_Control_L); sample("redo",0);
    key(XK_x,0); sample("ordinary",300);
    key(XK_space,XK_Control_L); sample("pointer-open",300);
    click(30,178); sample("blur",300);
    click(350,48); key(XK_space,XK_Control_L); sample("refocus-open",300);
    click(235,110); sample("pointer-pick",0);
    key(XK_z,XK_Control_L); sample("undo-pointer",0);
    key(XK_F5,0); key(XK_space,XK_Control_L); sample("explicit",300);
    key(XK_Down,0); sample("override",0);
    click(350,48); key(XK_space,XK_Control_L); sample("reopen",300);
    key(XK_F6,0); sample("removed",0);
    key(XK_z,XK_Control_L); sample("retained-undo",0);
    key(XK_y,XK_Control_L); sample("retained-redo",0);
    key(XK_9,XK_Shift_L); sample("minimal-paren",300);
    key(XK_z,XK_Control_L); sample("minimal-undo",0);
    key(XK_y,XK_Control_L); sample("minimal-redo",0);
    key(XK_F12,0); XCloseDisplay(display); return 0;
}
