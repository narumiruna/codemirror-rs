/* Only run on the replay's private X server. */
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
static void move(Display *d, Window w, int x, int y) {
    int rx,ry; Window child;
    if (!XTranslateCoordinates(d,w,DefaultRootWindow(d),x,y,&rx,&ry,&child) ||
        !XTestFakeMotionEvent(d,-1,rx,ry,0)) exit(2);
    XSync(d,False); usleep(80000);
}
static void button(Display *d,int n,Bool down) {
    if (!XTestFakeButtonEvent(d,n,down,0)) exit(2);
    XSync(d,False); usleep(80000);
}
int main(int argc,char **argv) {
    if(argc<3) return 2;
    Display *d=XOpenDisplay(NULL); if(!d) return 2;
    Window w=strtoul(argv[1],NULL,0); const char *action=argv[2];
    XSetInputFocus(d,w,RevertToParent,CurrentTime);
    if(strcmp(action,"key")==0 && argc==4){
        KeyCode key=XKeysymToKeycode(d,XStringToKeysym(argv[3])); if(!key)return 2;
        XTestFakeKeyEvent(d,key,True,0); XTestFakeKeyEvent(d,key,False,0);
    }else if(strcmp(action,"undo")==0){
        KeyCode ctrl=XKeysymToKeycode(d,XK_Control_L),z=XKeysymToKeycode(d,XK_z);
        XTestFakeKeyEvent(d,ctrl,True,0);XTestFakeKeyEvent(d,z,True,0);
        XTestFakeKeyEvent(d,z,False,0);XTestFakeKeyEvent(d,ctrl,False,0);
    }else if(strcmp(action,"chip")==0 && argc==5){
        int x=atoi(argv[3]),y=atoi(argv[4]);
        XImage *im=XGetImage(d,w,x,y,1,1,AllPlanes,ZPixmap);
        if(!im || (XGetPixel(im,0,0)&0xffffff)!=0x167d52) return 2;
        XDestroyImage(im);move(d,w,x,y);button(d,1,True);button(d,1,False);
    }else if(strcmp(action,"drag")==0 && argc==7){
        move(d,w,atoi(argv[3]),atoi(argv[4])); button(d,1,True);
        move(d,w,atoi(argv[5]),atoi(argv[6])); button(d,1,False);
    }else if(strcmp(action,"wheel")==0){move(d,w,60,60);button(d,5,True);button(d,5,False);
    }else if(strcmp(action,"initial")==0 || strcmp(action,"reflow")==0 || (strcmp(action,"selection")==0 && argc==6)){
        XImage *im=XGetImage(d,w,0,0,96,92,AllPlanes,ZPixmap);if(!im) return 2;
        if(strcmp(action,"selection")!=0){int a=0,b=0,ink=0;for(int y=0;y<92;y++) for(int x=0;x<96;x++){
            long v=XGetPixel(im,x,y)&0xffffff;a+=v==0x167d52;b+=v==0xbd5141;ink+=v==0x101010;}
            if(strcmp(action,"reflow")==0)printf("reflow inlineGone=%s blockKept=%s\n",a==0?"true":"false",b>=300?"true":"false");
            else printf("paint inline=%s block=%s ink=%s caret=%s\n",a>=80?"true":"false",b>=300?"true":"false",ink>5?"true":"false",(XGetPixel(im,9,4)&0xffffff)<0x505050?"true":"false");
        }else{int y=atoi(argv[5]);printf("paint selected=%s gap=%s\n",(XGetPixel(im,atoi(argv[3]),y)&0xffffff)==0xd7d4f0?"true":"false",(XGetPixel(im,atoi(argv[4]),y)&0xffffff)==0xd7d4f0?"true":"false");}
        XDestroyImage(im);
    }else{return 2;}
    XSync(d,False);XCloseDisplay(d);return 0;
}
