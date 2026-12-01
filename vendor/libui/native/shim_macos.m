// libui makes the program a regular application but never brings it to the front, so one
// started from a terminal opens its windows behind the terminal.
#import <Cocoa/Cocoa.h>

void ebe_libui_activate(void)
{
	[NSApp activateIgnoringOtherApps:YES];
}
