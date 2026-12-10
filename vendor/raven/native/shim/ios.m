// Where an iOS program that uses this package starts (`-e _ebe_ios_entry`).
//
// UIKit owns the main thread: it starts the application, calls the application's delegate
// and, once the scene is connected, the scene's. Only the display link it makes may call
// Raven's frame functions. So this entry starts UIKit, and the scene delegate calls the
// program's `main` once the scene is connected: the program starts Raven and builds its
// windows, and its own `raven::run` returns at once there. Each tick of the display link
// then draws a frame, and the program ends when Raven says its last window closed.
//
// A program that is not in an app (a test, or a tool started with `simctl spawn`) has no
// scene to connect and starts at `main` as on any other system.

#import <UIKit/UIKit.h>
#import <QuartzCore/QuartzCore.h>
#include <stdlib.h>

#include <raven/raven_core.h>

// From uikit_platform.m, which has no public header yet (an experimental function).
void rvn_uikit_set_display_link(CADisplayLink* link);

extern int main(int argc, char** argv);

static int g_argc;
static char** g_argv;
static int g_status;
static int g_started;

@interface EbeRavenAppDelegate : UIResponder <UIApplicationDelegate>
@end

@implementation EbeRavenAppDelegate
- (UISceneConfiguration*)application:(UIApplication*)application
	configurationForConnectingSceneSession:(UISceneSession*)session
	                               options:(UISceneConnectionOptions*)options {
	(void)application;
	(void)options;
	UISceneConfiguration* configuration = [[UISceneConfiguration alloc] initWithName:@"Default" sessionRole:session.role];
	configuration.delegateClass = NSClassFromString(@"EbeRavenSceneDelegate");
	return configuration;
}
@end

@interface EbeRavenSceneDelegate : UIResponder <UIWindowSceneDelegate>
@property (strong, nonatomic) CADisplayLink* link;
@end

@implementation EbeRavenSceneDelegate
- (void)scene:(UIScene*)scene
	willConnectToSession:(UISceneSession*)session
	             options:(UISceneConnectionOptions*)options {
	(void)scene;
	(void)session;
	(void)options;
	// the program builds its windows here; on iOS its own loop returns at once
	if (!g_started) {
		g_started = 1;
		g_status = main(g_argc, g_argv);
	}
	if (g_status != 0) {
		exit(g_status);
	}
	self.link = [CADisplayLink displayLinkWithTarget:self selector:@selector(tick:)];
	[self.link addToRunLoop:[NSRunLoop mainRunLoop] forMode:NSRunLoopCommonModes];
	// Raven pauses the link while it has nothing to draw, and resumes it for what changed
	rvn_uikit_set_display_link(self.link);
}

- (void)tick:(CADisplayLink*)link {
	// waits for nothing: Raven paused the link instead while idle
	if (!Rwait_frame(-1.0)) {
		[link invalidate];
		rvn_uikit_set_display_link(NULL);
		int status = Rget_exit_code();
		if (Ris_initialized()) Rshutdown();
		exit(status);
	}
}
@end

int ebe_ios_entry(int argc, char** argv) {
	@autoreleasepool {
		if ([[NSBundle mainBundle] bundleIdentifier] == nil) {
			return main(argc, argv);
		}
	}
	g_argc = argc;
	g_argv = argv;
	return UIApplicationMain(argc, argv, nil, NSStringFromClass([EbeRavenAppDelegate class]));
}
