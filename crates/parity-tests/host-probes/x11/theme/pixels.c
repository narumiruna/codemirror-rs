#define _POSIX_C_SOURCE 200809L
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <string.h>

extern Bool XTestFakeKeyEvent(Display *, unsigned int, Bool, unsigned long);
extern Bool XTestFakeMotionEvent(Display *, int, int, int, unsigned long);
extern Bool XTestFakeButtonEvent(Display *, unsigned int, Bool, unsigned long);

static unsigned long pixel(XImage *im, int x, int y) { return XGetPixel(im,x,y) & 0xffffff; }

// Capture one private GPUI frame after the requested input reached its target.
static XImage *capture(Display *d, Window w, int phase) {
    for (int i = 0; i < 180; i++) {
        XImage *im = XGetImage(d, w, 0, 0, 460, 370, AllPlanes, ZPixmap);
        if (!im) exit(2);
        if (pixel(im, 6, 6) == (unsigned long)(0xc83400 + phase)) return im;
        if (i==179) fprintf(stderr,"marker=%06lx body=%06lx panel=%06lx\n",XGetPixel(im,6,6),XGetPixel(im,430,200),XGetPixel(im,430,10));
        XDestroyImage(im);
        if (i % 10 == 0) {
            XEvent e = {.xexpose = {.type=Expose, .window=w, .width=440, .height=322}};
            XSendEvent(d, w, False, ExposureMask, &e);
            XFlush(d);
        }
        nanosleep(&(struct timespec){.tv_nsec=25000000}, NULL);
    }
    fprintf(stderr, "theme frame %d did not acquire focus and paint\n", phase);
    exit(3);
}
static void key(Display *d, KeySym k) {
    KeyCode code = XKeysymToKeycode(d, k);
    if (!code || !XTestFakeKeyEvent(d,code,True,0) || !XTestFakeKeyEvent(d,code,False,0)) exit(4);
    XSync(d,False);
}
static void click(Display *d, Window w, int x, int y) {
    Window child;
    int rx, ry;
    if (!XTranslateCoordinates(d,w,DefaultRootWindow(d),x,y,&rx,&ry,&child) ||
        !XTestFakeMotionEvent(d,DefaultScreen(d),rx,ry,0) || !XTestFakeButtonEvent(d,1,True,0) ||
        !XTestFakeButtonEvent(d,1,False,0)) exit(4);
    XSync(d,False);
}
static int distance(unsigned long a, unsigned long b) {
    int n=0;
    for(int s=0;s<=16;s+=8) {int v=(int)((a>>s)&255)-(int)((b>>s)&255); n+=v*v;}
    return n;
}
// Most opaque glyph pixel within this text run; do not use its declared color.
static unsigned long ink(XImage *im, int x, int y, int width, int height, unsigned long base) {
    unsigned long found=base;
    for(int j=y;j<y+height;j++) for(int i=x;i<x+width;i++) {
        unsigned long p=pixel(im,i,j);
        if(distance(p,base)>distance(found,base)) found=p;
    }
    return found;
}
// Normalize the band positions to the glyph baseline, not window placement.
// The flat base of the unadorned capital A is one line above the link.
static void decoration(XImage *im, const char *label, int light) {
    unsigned long bg=pixel(im,430,200);
    int baseline=0;
    for(int y=220;y<252;y++) for(int x=52;x<66;x++)
        if(pixel(im,x,y)!=bg) baseline=y+1+32;
    if(!baseline) { fprintf(stderr,"missing control glyph\n"); exit(5); }
    printf("decoration %s ",label);
    int bands=0, row=-1;
    for(int y=baseline-12;y<baseline+14;) {
        if(pixel(im,153,y)==0x7d8799) row=y;
        unsigned long color=pixel(im,270,y);
        if(color==bg) { y++; continue; }
        int start=y++;
        while(y<baseline+14 && pixel(im,270,y)==color) {
            if(pixel(im,153,y)==0x7d8799) row=y;
            y++;
        }
        printf("%s%06lx@%d+%d",bands++?"/":"",color,start-baseline,y-start);
    }
    if(!light) {
        if(row<0) {fprintf(stderr,"missing syntax underline\n"); exit(5);}
        // Sample the interior of each glyph cell, not just one hole in the word.
        const int left[]={183,198,212,82};
        for(int i=0;i<4;i++) {
            int holes=0;
            for(int x=left[i];x<left[i]+13;x++) {
                unsigned long p=pixel(im,x,row);
                holes |= p==bg;
                if ((i==3 || strcmp(label,"no-skip")==0) && p!=0x7d8799) {
                    fprintf(stderr,"%s: incomplete underline at %d,%d\n",label,x,row); exit(5);
                }
            }
            printf("%s%s",i==0?" gyp=":i==3?" o=":"/",holes?"gap":"solid");
        }
    }
    putchar('\n');
}
int main(int argc, char **argv) {
    if(argc!=2) return 1;
    Window w=strtoul(argv[1],NULL,0);
    Display *d=XOpenDisplay(NULL);
    if(!d || !w) return 2;
    XSetInputFocus(d,w,RevertToParent,CurrentTime);
    const char *names[]={"initial editor","peer editor","field field","light field","light-peer field","refocus editor"};
    for(int phase=0;phase<6;phase++) {
        if(phase==1 || phase==4) key(d,XK_F2);
        if(phase==2) click(d,w,200,22);
        if(phase==3) key(d,XK_F3);
        if(phase==5) click(d,w,340,80);
        XImage *im=capture(d,w,phase);
        unsigned long bg=pixel(im,430,200), panel=pixel(im,430,10), tip=pixel(im,240,300);
        printf("%s",names[phase]);
        int samples[][3]={{50,60,50},{66,124,78},{167,124,38},{224,124,68},{50,156,68},{20,156,13},{20,220,66}};
        for(unsigned i=0;i<sizeof(samples)/sizeof(samples[0]);i++)
            printf(" %06lx",ink(im,32+samples[i][0],samples[i][1],samples[i][2],32,bg));
        int width=0;
        unsigned long edge=pixel(im,430,47);
        for(int y=47;y>=0 && pixel(im,430,y)==edge;y--) width++;
        if(phase>=2 && phase<=4 && (pixel(im,200,7)!=pixel(im,200,6) || pixel(im,260,20)!=0xffffff)) {
            fprintf(stderr,"missing platform field focus ring at phase %d\n",phase); return 5;
        }
        printf(" %06lx %06lx %dpx:%06lx %06lx %06lx %06lx",ink(im,20,0,110,40,panel),panel,width,edge,
               pixel(im,200,6),ink(im,20,286,120,36,tip),tip);
        unsigned long outside=pixel(im,400,366), dot=outside;
        int dots=0;
        for(int x=400;x<436;x++) if(pixel(im,x,364)!=outside) {dot=pixel(im,x,364); dots++;}
        if(dots==36) {fprintf(stderr,"unexpected solid focus edge\n"); return 5;}
        if(dots) printf(" %06lx",dot); else printf(" -");
        unsigned long bottom=pixel(im,430,358), cell=pixel(im,28,76);
        printf(" %06lx %06lx %06lx",ink(im,20,327,100,35,bottom),bottom,ink(im,0,60,24,32,cell));
        // The space in the link has no glyph ink. Read the two separate strokes.
        unsigned long lower=bg, upper=bg;
        int strike_end=0;
        for(int y=252;y<284;y++) {
            unsigned long p=pixel(im,153,y);
            if(p==0xff0000) {upper=p; strike_end=y;}
            else if(strike_end && y>strike_end+1 && distance(p,bg)>distance(lower,bg)) lower=p;
        }
        printf(" %06lx/",upper);
        if(lower==bg) puts("-"); else printf("%06lx\n",lower);
        if(phase>=3) {
            const char *labels[]={"light","light-peer","refocus"};
            // Clear of glyph ink, inside the host-marked '(' on the first line.
            printf("bracket %s %06lx\n",labels[phase-3],pixel(im,72,62));
        }
        if(phase==3) decoration(im,"light",1);
        if(phase==0) {
            decoration(im,"initial",0);
            XDestroyImage(im);
            key(d,XK_F4);
            im=capture(d,w,6);
            decoration(im,"no-skip",0);
            key(d,XK_F4);
            XDestroyImage(im);
            im=capture(d,w,0);
            XDestroyImage(im);
            key(d,XK_F5);
            im=capture(d,w,7);
            decoration(im,"restyled",0);
            key(d,XK_F5);
            XDestroyImage(im);
            im=capture(d,w,0);
        }
        XDestroyImage(im);
    }
    key(d,XK_F12);
    XCloseDisplay(d);
    return 0;
}
