# Run only through xvfb-run. Tk owns the text window, font layout and event queue.
package require Tk
wm geometry . 250x300
text .t -font TkFixedFont -wrap none -padx 5 -pady 4
pack .t -fill both -expand yes
update
focus -force .t
bind .t <KeyPress> {if {[lsearch -exact {Shift_L Alt_L Control_L} %K] < 0} {set observed [list %K %s]}; break}
proc request {op args} {
    switch -- $op {
        layout {
            .t delete 1.0 end
            .t insert 1.0 [join $args \n]
            update
            lassign [.t dlineinfo 1.0] x y w h
            lassign [.t dlineinfo end-1c] _ last _ lh
            return [list 0 $y [winfo width .t] [expr {$last+$lh}] $h [winfo height .]]
        }
        key {
            set keys [string map {Arrow {} PageUp Prior PageDown Next Shift Shift_L Alt Alt_L} [lindex $args 0]]
            unset -nocomplain ::observed
            exec [lindex $::argv 0] {*}[split $keys -]
            set timer [after 2000 {set ::observed timeout}]; vwait ::observed; after cancel $timer
            return $::observed
        }
        box {
            lassign [.t bbox "1.0 + [lindex $args 0] chars"] x y w h
            return [list $x $y $h]
        }
        hit {
            lassign $args x y
            set i [.t index @[expr {int($x)}],[expr {int($y)}]]
            lassign [.t bbox $i] left top w h
            set pos [expr {int([.t count -chars 1.0 $i])}]
            if {[.t compare $i < "$i lineend"] && $x > $left+$w/2.0} {return [list [expr {$pos+1}] -1]}
            return [list $pos 1]
        }
    }
    error "unknown request $op"
}
while {[gets stdin line] >= 0} {
    if {[catch {request {*}$line} result]} {puts stderr $::errorInfo; exit 1}
    puts $result; flush stdout
}
exit
