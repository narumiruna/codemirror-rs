/* Run only on the replay's private X display. Read the actual selected row,
   not coordinates reported by the editor, for both paint checks and picks. */
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
extern int XTestFakeKeyEvent(Display *, unsigned int, Bool, unsigned long);
extern int XTestFakeButtonEvent(Display *, unsigned int, Bool, unsigned long);
extern int XTestFakeMotionEvent(Display *, int, int, int, unsigned long);
static void key(Display *d, KeySym k, Bool down) {XTestFakeKeyEvent(d,XKeysymToKeycode(d,k),down,0);}
static unsigned color(XImage *im,int x,int y) { return XGetPixel(im,x,y)&0xffffff; }
int main(int argc,char **argv) {
    if(argc!=3)return 2;
    Display *d=XOpenDisplay(NULL); if(!d)return 2;Window w=strtoul(argv[1],NULL,0);
    XSetInputFocus(d,w,RevertToParent,CurrentTime);
    if(!strcmp(argv[2],"narrow") || !strcmp(argv[2],"wide")) {
        XResizeWindow(d,w,!strcmp(argv[2],"narrow")?300:900,400);
    } else if(!strcmp(argv[2],"both")||!strcmp(argv[2],"placement")||!strcmp(argv[2],"paint")||!strcmp(argv[2],"pick")||!strcmp(argv[2],"disabled")||!strcmp(argv[2],"absent")) {
        XWindowAttributes a;XGetWindowAttributes(d,w,&a);
        XImage *im=XGetImage(d,w,0,0,a.width,a.height,AllPlanes,ZPixmap);if(!im)return 2;
        int l=a.width,r=-1,t=a.height,b=-1;
        unsigned target=!strcmp(argv[2],"disabled")?0x777777:0x1177cc;
        int absent=1;
        for(int y=0;y<a.height;y++)for(int x=0;x<a.width;x++){
            unsigned c=color(im,x,y); if(c==0xff00ff||c==0x1177cc)absent=0;
            if(c!=target)continue;
            if(target==0x777777 && color(im,240,y)!=target)continue;
            if(x<l)l=x;
            if(x>r)r=x;
            if(y<t)t=y;
            if(y>b)b=y;
        }
        if(!strcmp(argv[2],"absent")) {printf("absent %s\n",absent?"true":"false");XDestroyImage(im);XCloseDisplay(d);return 0;}
        if(r<l){fputs("no presented selected row\n",stderr);return 1;}
        if(!strcmp(argv[2],"placement")||!strcmp(argv[2],"both")) {
            int il=a.width,ir=-1,it=a.height;
            for(int y=0;y<a.height;y++)for(int x=0;x<a.width;x++)if(color(im,x,y)==0xab34ef){
                if(x<il)il=x;
                if(x>ir)ir=x;
                if(y<it)it=y;
            }
            if(ir<il)return 1;
            if(!strcmp(argv[2],"both")&&(l<ir-il+20||a.width-r<ir-il+20)){fputs("not enough room on both sides\n",stderr);return 1;}
            printf("placement %s %s %s\n", (l+r)<a.width?"list-left":"list-right", ir<l?"left":il>r?"right":(il-l<r-ir?"inset-left":"inset-right"), it>b?"below":"beside");
        } else if(!strcmp(argv[2],"pick")) {
            int x,y;Window child;XTranslateCoordinates(d,w,DefaultRootWindow(d),r-5,(t+b)/2,&x,&y,&child);
            XTestFakeMotionEvent(d,-1,x,y,0);XTestFakeButtonEvent(d,1,True,20);XTestFakeButtonEvent(d,1,False,20);
        } else {
            int label=0,info=0,badge=0;for(int y=t+1;y<b;y++) {
                for(int x=l;x<=r;x++)badge|=color(im,x,y)==0xff00ff;
                for(int x=l+26;x<l+94&&x<r;x++) {unsigned c=color(im,x,y);label|=(c>>16)>180&&((c>>8)&255)>180&&(c&255)>180;}
                for(int x=r+3;x<r+170&&x<a.width;x++){unsigned c=color(im,x,y);info|=(c>>16)<130&&((c>>8)&255)<130&&(c&255)<130;}
            }
            printf("paint %06x label=%s info=%s badge=%s at-start=%s\n",color(im,r-5,(t+b)/2),label?"true":"false",info?"true":"false",badge?"true":"false",l<4?"true":"false");
        }
        XDestroyImage(im);
    }else if(!strcmp(argv[2],"outside")) {int x,y;Window child;XImage *im=XGetImage(d,w,80,155,1,1,AllPlanes,ZPixmap);if(!im||color(im,0,0)!=0xf49237){fputs("outside control not painted\n",stderr);return 1;}XDestroyImage(im);XTranslateCoordinates(d,w,DefaultRootWindow(d),80,155,&x,&y,&child);XTestFakeMotionEvent(d,-1,x,y,0);XTestFakeButtonEvent(d,1,True,25);XTestFakeButtonEvent(d,1,False,25);
    }else if(!strcmp(argv[2],"start")){key(d,XK_Control_L,True);key(d,XK_space,True);key(d,XK_space,False);key(d,XK_Control_L,False);}
    else {KeySym k=XStringToKeysym(argv[2]);if(!k)return 2;key(d,k,True);key(d,k,False);}
    XSync(d,False);XCloseDisplay(d);return 0;
}
