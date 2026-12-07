#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

extern Bool XTestFakeKeyEvent(Display *, unsigned int, Bool, unsigned long);
extern Bool XTestFakeMotionEvent(Display *, int, int, int, unsigned long);
extern Bool XTestFakeButtonEvent(Display *, unsigned int, Bool, unsigned long);

static void key(Display *d, KeySym sym, Bool pressed) {
    KeyCode code = XKeysymToKeycode(d, sym);
    if (!code || !XTestFakeKeyEvent(d, code, pressed, 0)) exit(6);
    XSync(d, False);
}
static void tap(Display *d, KeySym sym) {
    key(d, sym, True);
    key(d, sym, False);
}
static void chord(Display *d, KeySym modifier, KeySym sym) {
    key(d, modifier, True);
    tap(d, sym);
    key(d, modifier, False);
}
static void control_chord(Display *d, KeySym sym) {
    chord(d, XK_Control_L, sym);
}
static void control_shift(Display *d, KeySym sym) {
    key(d, XK_Control_L, True);
    chord(d, XK_Shift_L, sym);
    key(d, XK_Control_L, False);
}
static void pause_render(void) {
    struct timespec delay = { .tv_nsec = 500 * 1000 * 1000 };
    nanosleep(&delay, NULL);
}
static unsigned long pixel_at(Display *d, Window w, int x, int y) {
    XImage *image = XGetImage(d, w, x, y, 1, 1, AllPlanes, ZPixmap);
    if (!image) exit(4);
    unsigned long pixel = XGetPixel(image, 0, 0) & 0xffffff;
    XDestroyImage(image);
    return pixel;
}
static void sample(Display *d, Window w, int x, int y, const char *label) {
    printf("paint=%s value=#%06lx\n", label, pixel_at(d, w, x, y));
}
static int wait_for_frame(Display *d, Window w, unsigned long marker, int refresh) {
    const struct timespec delay = { .tv_nsec = 25 * 1000 * 1000 };
    for (int attempt = 0; attempt < 400; attempt++) {
        if (pixel_at(d, w, 8, 8) == marker) return 1;
        if (refresh && attempt % 10 == 0) {
            // A private X11 window can map before its first frame. Request a redraw.
            XEvent event = {.xexpose = {.type = Expose, .window = w, .width = 16, .height = 16}};
            XSendEvent(d, w, False, ExposureMask, &event);
            XFlush(d);
        }
        nanosleep(&delay, NULL);
    }
    return 0;
}
static void wait_for_editor_frame(Display *d, Window w, size_t phase) {
    // The marker establishes frame presentation without requiring the colors under test.
    if (wait_for_frame(d, w, 0xc83400 | phase, phase == 0)) return;
    fprintf(stderr, "editor frame %zu not presented\n", phase);
    exit(4);
}
static int color_distance(unsigned long a, unsigned long b) {
    int distance = 0;
    for (int shift = 0; shift <= 16; shift += 8) {
        int delta = (int)((a >> shift) & 0xff) - (int)((b >> shift) & 0xff);
        distance += delta * delta;
    }
    return distance;
}
// Require actual raster output from the inline-code run, not a scene marker.
static int has_doc_paint(Display *d, Window w, unsigned long color) {
    XImage *img=XGetImage(d,w,20,35,330,140,AllPlanes,ZPixmap);
    if (!img) return 0;
    int found=0;
    for(int y=0;y<img->height;y++) for(int x=0;x<img->width;x++)
        if ((XGetPixel(img,x,y)&0xffffff)==color) found++;
    XDestroyImage(img);
    return found>10;
}
static void sample_highlighting(Display *d, Window w, const char *label) {
    XImage *background = XGetImage(d, w, 60, 100, 1, 1, AllPlanes, ZPixmap);
    XImage *text = XGetImage(d, w, 35, 12, 40, 28, AllPlanes, ZPixmap);
    if (!background || !text) exit(4);
    unsigned long base = XGetPixel(background, 0, 0) & 0xffffff;
    unsigned long selected = base;
    int best = 0;
    // Find the most opaque foreground sample in the shaped Head run.
    for (int y = 0; y < text->height; y++) {
        for (int x = 0; x < text->width; x++) {
            unsigned long pixel = XGetPixel(text, x, y) & 0xffffff;
            int distance = color_distance(base, pixel);
            if (distance > best) {
                best = distance;
                selected = pixel;
            }
        }
    }
    printf("glyph=%s value=#%06lx\n", label, selected);
    XDestroyImage(background);
    XDestroyImage(text);

    // A horizontal stroke across Link is longer than the strokes of its glyphs.
    XImage *link = XGetImage(d, w, 296, 12, 38, 28, AllPlanes, ZPixmap);
    if (!link) exit(4);
    int longest = 0;
    for (int y = 0; y < link->height; y++) {
        int run = 0;
        for (int x = 0; x < link->width; x++) {
            int distance = color_distance(base, XGetPixel(link, x, y));
            run = distance >= 100 ? run + 1 : 0;
            if (run > longest) longest = run;
        }
    }
    printf("raster=%s/Link underline=%s\n", label, longest >= 26 ? "true" : "false");
    XDestroyImage(link);
}
static void move_cursor(Display *d, Window w, int x, int y) {
    int rx, ry;
    Window child;
    int screen = DefaultScreen(d);
    if (!XTranslateCoordinates(d, w, RootWindow(d, screen), x, y, &rx, &ry, &child)) exit(6);
    if (!XTestFakeMotionEvent(d, screen, rx, ry, 0)) exit(6);
    XSync(d, False);
}
static void click(Display *d, Window w, int x, int y) {
    move_cursor(d, w, x, y);
    if (!XTestFakeButtonEvent(d, 1, True, 0) || !XTestFakeButtonEvent(d, 1, False, 0)) exit(6);
    XSync(d, False);
}
// Locate actual control fills and shaped link underlines, not precomputed coordinates.
static void hit_doc_link(Display *d, Window w, int table) {
    XWindowAttributes a;
    if (!XGetWindowAttributes(d,w,&a)) exit(4);
    XImage *img=XGetImage(d,w,0,0,a.width,a.height,AllPlanes,ZPixmap);
    if (!img) exit(4);
    int control_x=-1, control_y=-1, unchecked_y=-1, unchecked_x=-1;
    int xhit=-1,yhit=-1,end=-1,rows=0,last_y=-2;
    for (int y=0;y<a.height;y++) {
        int run=0,best=0,right=0;
        for (int x=0;x<a.width;x++) {
            unsigned long p=XGetPixel(img,x,y)&0xffffff;
            if (control_x==-1 && p==0x718395) {control_x=x+4;control_y=y+4;}
            if (unchecked_y==-1 && p==0xf3f3f3) {unchecked_x=x;unchecked_y=y;}
            run=p==0x154577 ? run+1 : 0;
            if (run>best) {best=run;right=x;}
        }
        if (best>=14) {
            if (last_y+1<y) {
                rows++;
                if(end<0) {xhit=right-best/2;yhit=y-4;end=right;}
                else if(abs(end-right)>2) {fprintf(stderr,"unaligned table links: %d %d\n",end,right);exit(4);}
            }
            last_y=y;
        }
    }
    XDestroyImage(img);
    if(rows!=(table?2:1)) {fprintf(stderr,"found %d link underlines\n",rows);exit(4);}
    if(table) {
        if(control_x<0 || unchecked_y<=control_y || unchecked_x<=control_x || unchecked_y>=yhit) {fprintf(stderr,"missing nested task controls\n");exit(4);}
        click(d,w,control_x,control_y);
    }
    click(d,w,xhit,yhit);
}
static void text_drag(Display *d, Window w, int from, int to, int mode) {
    move_cursor(d, w, from, 26);
    if (!XTestFakeButtonEvent(d, 1, True, 0)) exit(6);
    XSync(d, False);
    move_cursor(d, w, from + 7, 26);
    pause_render();
    move_cursor(d, w, to, 26);
    pause_render();
    if (mode == 0) sample(d, w, to, 35, "drop-cursor");
    if (mode == 1) key(d, XK_Control_L, True);
    if (mode == 2) move_cursor(d, w, 355, 66);
    if (!XTestFakeButtonEvent(d, 1, False, 0)) exit(6);
    XSync(d, False);
    if (mode == 1) key(d, XK_Control_L, False);
    pause_render();
}
int main(int argc, char **argv) {
    if (argc != 3 && argc != 4 && argc != 5 && argc != 8) return 2;
    Display *d = XOpenDisplay(NULL);
    if (!d) return 3;
    Window w = strtoul(argv[1], NULL, 16);
    if (argc == 3 && strcmp(argv[2], "scene-ready") == 0) {
        if (!wait_for_frame(d, w, 0xc83400, 1)) {
            fprintf(stderr, "scene frame not presented\n");
            XCloseDisplay(d);
            return 4;
        }
        XCloseDisplay(d);
        return 0;
    }
    XSetInputFocus(d, w, RevertToParent, CurrentTime);
    XSync(d, False);
    if (argc == 5 && strcmp(argv[2], "deletion") == 0) {
        const char *phases[] = {"initial", "no-changes", "no-syntax", "no-layer"};
        int left = atoi(argv[3]), width = atoi(argv[4]) - left;
        if (width <= 0) return 2;
        for (size_t i = 0; i < 4; i++) {
            if (i) tap(d, XK_F1 + i);
            wait_for_editor_frame(d, w, i);
            XImage *im = XGetImage(d, w, left, 40, width, 16, AllPlanes, ZPixmap);
            if (!im) return 4;
            unsigned long base = XGetPixel(im, 0, 0) & 0xffffff, glyph = base;
            for (int y = 0; y < im->height; y++)
                for (int x = 0; x < im->width; x++) {
                    unsigned long p = XGetPixel(im, x, y) & 0xffffff;
                    if (color_distance(p, base) > color_distance(glyph, base)) glyph = p;
                }
            printf("glyph=deletion-%s value=#%06lx\npaint=deletion-%s value=#%06lx\n",
                   phases[i], glyph, phases[i], base);
            XDestroyImage(im);
        }
        tap(d, XK_F12);
        XCloseDisplay(d);
        return 0;
    }
    if (argc == 5) {
        if (strcmp(argv[2], "drag") != 0) return 2;
        int from = atoi(argv[3]), to = atoi(argv[4]);
        for (int mode = 0; mode < 3; mode++) {
            text_drag(d, w, from, to, mode);
            if (mode != 2) { control_chord(d, XK_z); pause_render(); }
        }
        tap(d, XK_F12);
        XCloseDisplay(d);
        return 0;
    }
    if (argc == 8) {
        if (strcmp(argv[2], "bidi") != 0) return 2;
        click(d, w, atoi(argv[3]), 26);
        pause_render();
        tap(d, XK_Right);
        pause_render();
        chord(d, XK_Shift_L, XK_Left);
        pause_render();
        sample(d, w, atoi(argv[4]), 38, "bidi-selected");
        sample(d, w, atoi(argv[5]), 38, "bidi-adjacent");
        tap(d, XK_Left);
        pause_render();
        tap(d, XK_Left);
        pause_render();
        tap(d, XK_Right);
        pause_render();
        for (int i = 0; i < 2; i++) {
            tap(d, XK_Right);
            pause_render();
        }
        for (int i = 0; i < 2; i++) {
            chord(d, XK_Shift_L, XK_Left);
            pause_render();
        }
        sample(d, w, atoi(argv[4]), 38, "bidi-split-left");
        sample(d, w, atoi(argv[6]), 38, "bidi-split-gap");
        sample(d, w, atoi(argv[7]), 38, "bidi-split-right");
        tap(d, XK_F3);
        pause_render();
        XCloseDisplay(d);
        return 0;
    }
    if (argc == 3) {
        if (strcmp(argv[2], "goto") == 0) {
            tap(d, XK_F1);
            const char *inputs[] = {"32:2", "-8", "99", "x", "99"};
            for (size_t i = 0; i < sizeof(inputs)/sizeof(*inputs); i++) {
                key(d, XK_Control_L, True); chord(d, XK_Alt_L, XK_g); key(d, XK_Control_L, False);
                pause_render(); tap(d, XK_F1);
                for (const char *s = inputs[i]; *s; s++) {
                    if (*s == ':') chord(d, XK_Shift_L, XK_semicolon);
                    else tap(d, (KeySym)*s);
                }
                pause_render(); tap(d, XK_F1);
                if (i == 0) {
                    chord(d, XK_Shift_L, XK_Left); pause_render(); tap(d, XK_F1);
                    tap(d, XK_2); pause_render(); tap(d, XK_F1);
                }
                tap(d, i == 2 ? XK_Escape : XK_Return);
                pause_render(); tap(d, XK_F1);
            }
            tap(d, XK_F12);
        } else if (strcmp(argv[2], "parent-syntax") == 0) {
            for (int i = 0; i < 10; i++) {
                control_chord(d, XK_i);
                pause_render();
            }
            tap(d, XK_F12);
        } else if (strcmp(argv[2], "cut") == 0) {
            control_chord(d, XK_x);
            pause_render();
        } else if (strcmp(argv[2], "paste") == 0) {
            control_chord(d, XK_v);
            pause_render();
            control_chord(d, XK_z);
            pause_render();
            control_chord(d, XK_z);
            pause_render();
            tap(d, XK_F5);
            pause_render();
            control_chord(d, XK_f);
            pause_render();
            sample(d, w, 132, 120, "search-panel");
            sample(d, w, 132, 129, "search-panel-edge");
            sample(d, w, 31, 100, "search-field-edge");
            sample(d, w, 28, 11, "search-seeded-outline");
            control_chord(d, XK_g);
            pause_render();
            tap(d, XK_b);
            pause_render();
            sample(d, w, 39, 11, "search-edited-outline");
            tap(d, XK_Return);
            pause_render();
            tap(d, XK_BackSpace);
            pause_render();
            sample(d, w, 39, 11, "search-reset-background");
            tap(d, XK_Escape);
            pause_render();
            tap(d, XK_F6);
            pause_render();
            chord(d, XK_Shift_L, XK_9);
            pause_render();
            pause_render();
            tap(d, XK_x);
            pause_render();
            pause_render();
            chord(d, XK_Shift_L, XK_0);
            pause_render();
            for (int i = 0; i < 3; i++) {
                control_chord(d, XK_z);
                pause_render();
            }
            const KeySym modes[] = {XK_F7, XK_F8, XK_F9, XK_F10, XK_F11};
            const char *labels[] = {"f7", "f8", "f9", "f10", "f11"};
            for (size_t i = 0; i < sizeof(modes) / sizeof(modes[0]); i++) {
                tap(d, modes[i]);
                wait_for_editor_frame(d, w, i + 7);
                sample_highlighting(d, w, labels[i]);
            }
            tap(d, XK_F1);
            pause_render();
            tap(d, XK_dead_acute);
            pause_render();
            tap(d, XK_e);
            pause_render();
            control_chord(d, XK_z);
            pause_render();
            tap(d, XK_F2);
            pause_render();
        } else if (strcmp(argv[2], "completion") == 0) {
            control_chord(d, XK_space);
            pause_render();
            sample(d, w, 110, 52, "completion-first");
            sample(d, w, 110, 76, "completion-other");
            tap(d, XK_Page_Down);
            pause_render();
            sample(d, w, 110, 124, "page-first");
            tap(d, XK_Page_Down);
            pause_render();
            sample(d, w, 110, 124, "page-last");
            tap(d, XK_Page_Up);
            pause_render();
            sample(d, w, 110, 52, "page-back");
            tap(d, XK_Page_Up);
            pause_render();
            sample(d, w, 110, 52, "page-top");
            tap(d, XK_Down);
            pause_render();
            sample(d, w, 110, 76, "completion-next");
            tap(d, XK_l);
            pause_render();
            pause_render();
            tap(d, XK_Return);
            pause_render();
            control_chord(d, XK_z);
            pause_render();
            control_chord(d, XK_space);
            pause_render();
            tap(d, XK_Down);
            pause_render();
            tap(d, XK_period);
            pause_render();
            control_chord(d, XK_z);
            pause_render();
            control_chord(d, XK_space);
            pause_render();
            tap(d, XK_Escape);
            pause_render();
            tap(d, XK_F4);
            pause_render();
        } else if (strcmp(argv[2], "completion-pointer") == 0) {
            control_chord(d, XK_space);
            pause_render();
            sample(d, w, 110, 52, "pointer-partial");
            tap(d, XK_F10);
            pause_render();
            tap(d, XK_l);
            pause_render();
            sample(d, w, 110, 52, "pointer-stale");
            sample(d, w, 110, 100, "pointer-stale-source");
            click(d, w, 80, 100);
            pause_render();
            click(d, w, 80, 76);
            pause_render();
            control_chord(d, XK_z);
            pause_render();
            tap(d, XK_F5);
            pause_render();
        } else if (strcmp(argv[2], "collab") == 0) {
            tap(d, XK_x); pause_render();
            click(d, w, 190, 106); pause_render();
            tap(d, XK_y); pause_render();
            tap(d, XK_F2); pause_render();
            tap(d, XK_F3); pause_render();
            tap(d, XK_F4); pause_render();
            control_chord(d, XK_z); pause_render();
            tap(d, XK_F6); pause_render();
            tap(d, XK_F7); pause_render();
            tap(d, XK_F5); pause_render();
            click(d, w, 190, 26); pause_render();
            control_chord(d, XK_z); pause_render();
            tap(d, XK_F5); pause_render();
            control_chord(d, XK_y); pause_render();
            tap(d, XK_F5); pause_render();
            click(d, w, 190, 106); pause_render();
            control_chord(d, XK_y); pause_render();
            tap(d, XK_F5); pause_render();
            tap(d, XK_F12);
        } else if (strcmp(argv[2], "gutter") == 0) {
            pause_render();
            sample(d, w, 18, 64, "gutter");
            sample(d, w, 18, 20, "gutter-active");
            click(d, w, 12, 72);
            pause_render();
            click(d, w, 36, 22);
            pause_render();
            click(d, w, 73, 22);
            pause_render();
            tap(d, XK_F2);
            pause_render();
            tap(d, XK_F12);
        } else if (strcmp(argv[2], "merge") == 0) {
            pause_render();
            sample(d, w, 13, 41, "merge-a");
            sample(d, w, 331, 41, "merge-b");
            click(d, w, 400, 111);
            pause_render();
            tap(d, XK_F2);
            pause_render();
            click(d, w, 295, 42);
            pause_render();
            tap(d, XK_F3);
            pause_render();
            click(d, w, 295, 239);
            pause_render();
            tap(d, XK_F12);
        } else if (strcmp(argv[2], "lint") == 0) {
            tap(d, XK_F8);
            pause_render();
            control_shift(d, XK_m);
            pause_render();
            sample(d, w, 200, 156, "lint-panel");
            sample(d, w, 14, 103, "lint-error");
            sample(d, w, 14, 127, "lint-warning");
            tap(d, XK_Down);
            pause_render();
            click(d, w, 70, 104);
            pause_render();
            tap(d, XK_Down);
            pause_render();
            tap(d, XK_r);
            pause_render();
            tap(d, XK_Return);
            pause_render();
            control_chord(d, XK_z);
            pause_render();
            control_shift(d, XK_m);
            pause_render();
            tap(d, XK_Home);
            pause_render();
            click(d, w, 106, 127);
            pause_render();
            tap(d, XK_Return);
            pause_render();
            control_chord(d, XK_z);
            pause_render();
            control_shift(d, XK_m);
            pause_render();
            tap(d, XK_Escape);
            pause_render();
            move_cursor(d, w, 24, 26);
            pause_render();
            sample(d, w, 110, 55, "lint-hover");
            tap(d, XK_BackSpace);
            pause_render();
            control_chord(d, XK_z);
            pause_render();
            tap(d, XK_F12);
        } else if (strcmp(argv[2], "completion-ime") == 0) {
            control_chord(d, XK_F9);
            control_chord(d, XK_space);
            pause_render();
        } else if (strcmp(argv[2], "next-option") == 0) {
            tap(d, XK_Down);
            pause_render();
        } else if (strcmp(argv[2], "preedit") == 0) {
            tap(d, XK_dead_acute);
            pause_render();
        } else if (strcmp(argv[2], "commit-e") == 0) {
            tap(d, XK_e);
            pause_render();
        } else if (strcmp(argv[2], "open-find") == 0) {
            control_chord(d, XK_f);
            pause_render();
        } else if (strcmp(argv[2], "clear-find") == 0) {
            tap(d, XK_BackSpace);
            pause_render();
        } else if (strcmp(argv[2], "close-find") == 0) {
            tap(d, XK_Escape);
            pause_render();
        } else if (strcmp(argv[2], "quit") == 0) {
            tap(d, XK_F12);
        } else if (strcmp(argv[2], "focus") == 0) {
            wait_for_editor_frame(d, w, 0);
        } else { return 2; }
        XCloseDisplay(d);
        return 0;
    }
    if (argc == 4 && strcmp(argv[2], "managed") == 0) {
        int hit = atoi(argv[3]);
        move_cursor(d, w, hit, 24);
        wait_for_editor_frame(d, w, 1); // hover presented
        if (!has_doc_paint(d,w,0xd4dced) || !has_doc_paint(d,w,0x256c31)) return 4;
        move_cursor(d, w, hit + 12, 24);
        wait_for_editor_frame(d, w, 2); // peer is holding the second hover
        tap(d, XK_Escape);
        control_shift(d, XK_space);
        wait_for_editor_frame(d, w, 3); // signature presented
        tap(d, XK_Escape);
        control_chord(d, XK_space);
        wait_for_editor_frame(d, w, 4); // picker accepts keyboard input
        if (!has_doc_paint(d,w,0xd4dced)) return 4;
        hit_doc_link(d,w,1);
        wait_for_editor_frame(d,w,12); // hit the first table link, not the whole row
        tap(d, XK_Down);
        wait_for_editor_frame(d, w, 11); // reviewed plaintext replaced the first item's Markdown
        if (has_doc_paint(d,w,0xd4dced) || !has_doc_paint(d,w,0x783571)) return 4;
        hit_doc_link(d,w,0);
        wait_for_editor_frame(d,w,13); // hit the host replacement link
        tap(d, XK_Return);
        wait_for_editor_frame(d, w, 5); // peer checked didChange
        tap(d, XK_F6);
        wait_for_editor_frame(d, w, 6); // preview join published
        tap(d, XK_Return);
        tap(d, XK_F8);
        wait_for_editor_frame(d, w, 7); // jump display queued behind row display
        tap(d, XK_F9);
        wait_for_editor_frame(d, w, 8); // target shown and replaced
        tap(d, XK_F10);
        wait_for_editor_frame(d, w, 9); // formatting error dialog mounted
        tap(d, XK_F11);
        wait_for_editor_frame(d, w, 10); // peer checked didClose AND replacement didOpen
        tap(d, XK_F12);
        XCloseDisplay(d);
        return 0;
    }
    if (strcmp(argv[2], "lsp-hover") == 0) {
        move_cursor(d, w, atoi(argv[3]), 84);
        pause_render();
        tap(d, XK_x);
        pause_render();
        tap(d, XK_F2);
        pause_render();
        tap(d, XK_F3);
        pause_render();
        sample(d, w, 240, 51, "lsp-hover");
        tap(d, XK_Right);
        pause_render();
        tap(d, XK_y);
        pause_render();
        tap(d, XK_F12);
        XCloseDisplay(d);
        return 0;
    }
    wait_for_editor_frame(d, w, 0);
    sample(d, w, 60, 100, "dark-root");
    sample(d, w, 60, 48, "dark-tooltip");
    tap(d, XK_F2);
    pause_render();
    sample(d, w, 60, 100, "light-root");
    sample(d, w, 60, 48, "light-tooltip-top");
    sample(d, w, 60, 83, "light-tooltip-bottom");
    click(d, w, atoi(argv[2]), 26);
    pause_render();
    key(d, XK_Shift_L, True);
    tap(d, XK_Left);
    key(d, XK_Shift_L, False);
    pause_render();
    sample(d, w, atoi(argv[3]), 38, "drawn-selection");
    tap(d, XK_BackSpace);
    pause_render();
    control_chord(d, XK_z);
    pause_render();
    tap(d, XK_F3);
    pause_render();
    tap(d, XK_Down);
    pause_render();
    tap(d, XK_Up);
    pause_render();
    tap(d, XK_Down);
    pause_render();
    key(d, XK_Shift_L, True);
    tap(d, XK_Home);
    key(d, XK_Shift_L, False);
    pause_render();
    sample(d, w, 18, 66, "wrapped-selection");
    tap(d, XK_F4);
    pause_render();
    control_chord(d, XK_c);
    pause_render();
    XCloseDisplay(d);
}
