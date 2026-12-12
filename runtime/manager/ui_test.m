// Hidden AppKit state/routing regression fixture. Never launches a helper or client.
#define main manager_application_main
#import "main.m"
#undef main

@interface TestManager : Manager
@property NSArray *lastArguments;
@property NSDictionary *lastRequest;
@property NSUInteger checksStarted;
@property BOOL approveRollback;
@property BOOL approveRemoval;
@property NSDictionary *activatedReview;
@property NSPasteboard *testPasteboard;
@end
@implementation TestManager
- (void)run:(NSArray *)arguments request:(NSDictionary *)request {self.lastArguments=arguments;self.lastRequest=request;}
- (BOOL)confirmRollback {return self.approveRollback;}
- (BOOL)confirmRemoval:(NSDictionary *)plan {return self.approveRemoval;}
- (BOOL)confirmDiscardAtStartup:(BOOL)installed {return YES;}
- (void)startUpdateCheck {self.checksStarted++;}
- (void)beginManagerActivation:(NSDictionary *)result {self.activatedReview=result;}
- (NSPasteboard *)technicalPasteboard {return self.testPasteboard;}
@end
static void require(BOOL condition, NSString *message) {
    if(!condition){fprintf(stderr,"%s\n",message.UTF8String);exit(1);}
}
static NSArray<NSView *> *descendants(NSView *view) {
    NSMutableArray *result=[NSMutableArray new];
    for(NSView *child in view.subviews){[result addObject:child];[result addObjectsFromArray:descendants(child)];}return result;
}
static NSView *identifiedView(NSView *root, NSString *identifier) {
    for(NSView *view in descendants(root))if([view.identifier isEqual:identifier])return view;return nil;
}
static void captureView(NSView *view, NSString *name) {
    NSString *directory=NSProcessInfo.processInfo.environment[@"COMPACT_MANAGER_SNAPSHOTS"];if(!directory)return;
    NSBitmapImageRep *bitmap=[view bitmapImageRepForCachingDisplayInRect:view.bounds];[view cacheDisplayInRect:view.bounds toBitmapImageRep:bitmap];
    // A hidden view has no window backing. Draw the native background behind
    // the captured content so screenshots also show light appearance text.
    NSGraphicsContext *context=[NSGraphicsContext graphicsContextWithBitmapImageRep:bitmap];
    [NSGraphicsContext saveGraphicsState];[NSGraphicsContext setCurrentContext:context];
    [view.effectiveAppearance performAsCurrentDrawingAppearance:^{
        [NSColor.windowBackgroundColor setFill];
        NSRectFillUsingOperation(NSMakeRect(0,0,bitmap.pixelsWide,bitmap.pixelsHigh),NSCompositingOperationDestinationOver);
    }];
    [NSGraphicsContext restoreGraphicsState];
    NSData *png=[bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    require([png writeToFile:[directory stringByAppendingPathComponent:name] atomically:YES],@"cannot retain native layout snapshot");
}
int main(void) {@autoreleasepool {
    [NSApplication sharedApplication];[NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
    NSString *iconPath=[[@(__FILE__) stringByDeletingLastPathComponent] stringByAppendingPathComponent:@"artwork/Manager.icns"];
    NSImage *appIcon=[[NSImage alloc] initWithContentsOfFile:iconPath];if(appIcon)NSApp.applicationIconImage=appIcon;
    [[NSUserDefaults standardUserDefaults] removeObjectForKey:@"DisableStartupUpdateChecks"];
    TestManager *manager=[TestManager new];[manager buildWindow];
    for(NSString *json in @[@"[]",@"1",@"\"text\"",@"null",@"{broken"]){require(managerResponse([json dataUsingEncoding:NSUTF8StringEncoding])==nil,@"malformed helper root reaches dictionary subscripting");}
    [manager applyInspection:@{@"state":@"not_installed",@"clients":@[],@"candidates":@[]}];
    require(manager.codex.state==NSControlStateValueOn && manager.skills.state==NSControlStateValueOn,@"default registration changed");
    require(!manager.installButton.enabled && !manager.checkButton.hidden && manager.checkButton.enabled && !manager.rollbackButton.enabled,@"fresh install cannot check bundled updates");
    require(manager.checksStarted==1,@"first inspection does not check updates");
    [manager applyInspection:@{@"state":@"not_installed",@"clients":@[@{@"name":@"codex",@"error":NSNull.null,@"profile":@"/owned/custom-codex",@"config":@"/owned/custom-codex/config.toml",@"binding":@{@"explanation":@"Confirmed stale source; review recovery."}}],@"candidates":@[]}];
    require([manager.clientHint.stringValue containsString:@"Confirmed stale source"] && [manager.clientHint.stringValue containsString:@"/owned/custom-codex/config.toml"],@"JSON null suppresses ownership guidance or effective profile");
    require(manager.advancedCard.hidden && manager.recoverButton.hidden && manager.cancelButton.hidden,@"fresh setup starts cluttered");
    manager.workspace=@"/owned/new";manager.inkscape=@"/owned/inkscape";[manager install:nil];
    require([manager.lastRequest[@"expect_installed"] isEqual:@NO] && !manager.lastRequest[@"configure_only"],@"new installation can overwrite a concurrent installation");
    NSDictionary *installed=@{@"distribution":@"v-test",@"runtime_distribution":@"v1.0.0",@"runtime_build":@"runtime-test",@"instructions_version":@"text-test",@"launcher_build":@"launcher-test",@"launcher_version":@1,@"rollback_available":@YES,@"channel":@"prerelease"};
    [manager applyInspection:@{@"state":@"installed",@"installed":installed,@"workspace":@"/owned/drawings",@"inkscape":@"/Applications/Inkscape.app/Contents/MacOS/inkscape",@"candidates":@[],@"clients":@[@{@"name":@"codex",@"binding":@{@"status":@"selected"}},@{@"name":@"claude",@"available":@NO}]}];
    require(manager.installButton.enabled && manager.checkButton.enabled && manager.rollbackButton.enabled,@"installed management actions unavailable");
    require(![manager.clientHint.stringValue containsString:@"was not found"],@"unselected client masks the next step");
    require([manager.runtimeOrigin containsString:@"v1.0.0"] && ![manager.summary.stringValue containsString:@"v-test"],@"runtime is labelled with a mixed pair tag");
    [manager install:nil];
    require([manager.lastRequest[@"expected_connected"] isEqual:@[@"codex"]] && [manager.lastRequest[@"expect_installed"] isEqual:@YES] && [manager.lastRequest[@"configure_only"] boolValue] && ![manager.lastRequest[@"workspace_changed"] boolValue] && ![manager.lastRequest[@"inkscape_changed"] boolValue] && ![manager.lastRequest[@"install_skills"] boolValue],@"unchanged settings can replace installed components or add a skill");
    manager.workspace=@"/owned/other";[manager changeOptions:manager.workspaceLabel];
    manager.updateAvailable=YES;[manager install:nil];
    require([manager.lastArguments.firstObject isEqual:@"install-prepare"] && [manager.lastRequest[@"configure_only"] boolValue] && [manager.lastRequest[@"workspace_changed"] boolValue] && ![manager.lastRequest[@"inkscape_changed"] boolValue],@"workspace change routed into update or offline install");
    NSString *settingsReview=[manager installationReview:@{@"configure_only":@YES,@"workspace_changed":@YES,@"installed":installed,@"changes":@[@"settings.json"]}];
    require([settingsReview containsString:@"/owned/other"] && [settingsReview containsString:@"runtime-test"] && [settingsReview containsString:@"text-test"],@"review hides selected folder or preserved components");
    NSString *versions=manager.installed.stringValue;NSString *summary=manager.summary.stringValue;
    [manager setPhase:@"failed" message:@"Owned synthetic failure"];
    require([manager.installed.stringValue isEqual:versions] && [manager.summary.stringValue isEqual:summary] && !manager.recoverButton.hidden,@"failure destroys installation context or hides recovery");
    manager.running=[NSTask new];[manager setPhase:@"busy" message:@"Owned synthetic operation"];
    require(!manager.installButton.enabled && !manager.checkButton.enabled && !manager.rollbackButton.enabled && !manager.codex.enabled && !manager.progress.hidden,@"busy operation allows conflicting actions");
    manager.running=nil;manager.preparation=@"owned-preparation";[manager setPhase:@"prepared" message:@"Reviewed changes"];
    require([manager.installButton.title isEqual:@"Save settings"] && !manager.cancelButton.hidden,@"prepared review cannot be activated or cancelled");
    [manager install:nil];require([manager.lastArguments isEqual:@[@"install-activate",@"--preparation",@"owned-preparation"]],@"primary action bypasses prepared activation");
    [manager changeOptions:manager.codex];require(manager.preparation==nil && manager.cancelButton.hidden,@"changed options retain stale preparation");
    manager.updateAvailable=YES;manager.configurationChanged=NO;[manager refreshControls];[manager install:nil];
    require([manager.installButton.title isEqual:@"Review update"] && [manager.lastArguments.firstObject isEqual:@"update"] && [manager.lastArguments containsObject:@"--check"],@"available update bypasses component review");
    NSDictionary *available=@{@"update_available":@YES,@"available":@{@"distribution":@"v99.0.0"},@"plan":@{@"release":@"v99.0.0",@"runtime":@{@"changes":@YES,@"to":@"87651234"},@"instructions":@{@"changes":@YES,@"to_content":@"112233445566"}}};
    NSUInteger generation=manager.generation;NSInteger channel=manager.channel.indexOfSelectedItem;NSString *installation=manager.installation;
    [manager applyCheck:available error:nil generation:generation installation:installation channel:channel];require(manager.updateAvailable && [manager.available.stringValue containsString:@"v99.0.0"],@"new update not offered");
    [manager applyCheck:@{@"update_available":@NO} error:nil generation:generation installation:installation channel:channel];require(!manager.updateAvailable,@"no-update response retained old offer");
    [manager applyCheck:@{@"update_available":@NO,@"plan":@{@"runtime":@{@"changes":@NO,@"reason":@"Installed version unknown"},@"instructions":@{@"changes":@NO,@"reason":@"Already installed"}}} error:nil generation:generation installation:installation channel:channel];
    require([manager.available.stringValue containsString:@"Installed version unknown"],@"no update hides the reason for preserving an unknown release");
    for(NSString *error in @[@"Offline",@"GitHub failed",@"The request timed out."]){[manager applyCheck:nil error:error generation:generation installation:installation channel:channel];require(!manager.updateAvailable && [manager.available.stringValue containsString:@"Local setup remains available"],@"network error blocks local setup");}
    [manager changeOptions:manager.codex];NSString *screen=manager.available.stringValue;
    [manager applyCheck:available error:nil generation:generation installation:installation channel:channel];require([manager.available.stringValue isEqual:screen] && !manager.updateAvailable,@"stale response replaced changed choices");
    [manager applyCheck:available error:nil generation:manager.generation installation:@"/other" channel:channel];require(!manager.updateAvailable,@"other installation response accepted");
    manager.preparation=@"reviewed";[manager applyCheck:available error:nil generation:manager.generation installation:installation channel:channel];require(!manager.updateAvailable,@"check replaced a prepared review");manager.preparation=nil;
    manager.running=[NSTask new];[manager applyCheck:available error:nil generation:manager.generation installation:installation channel:channel];require(!manager.updateAvailable,@"check replaced activation");manager.running=nil;
    [manager.channel selectItemAtIndex:0];[manager changeOptions:manager.channel];require(!manager.updateAvailable,@"channel change keeps a stale update selection");
    manager.configurationChanged=NO;[manager.channel selectItemAtIndex:1];[manager changeOptions:manager.channel];
    [manager applyCheck:available error:nil generation:manager.generation installation:manager.installation channel:1];[manager install:nil];
    require([manager.installButton.title isEqual:@"Review update"] && [manager.lastArguments.firstObject isEqual:@"update"] && [manager.lastArguments containsObject:@"--check"],@"channel update offer routes into offline installation");
    NSDictionary *plan=@{@"runtime":@{@"from":@"B",@"to":@"B",@"reason":@"Installed v3 is newer than v2"},@"instructions":@{@"from":@"same",@"to":@"same",@"changes":@YES,@"reason":@"Update available",@"from_content":@"abc",@"to_content":@"def"}};
    require([[manager componentReview:plan] containsString:@"abc → def"] && [[manager componentReview:plan] containsString:@"Installed v3 is newer"],@"review loses the actual instruction change or the reason for keeping a newer runtime");
    [manager applyInspection:@{@"state":@"installed",@"installed":installed,@"workspace":@"/owned/current",@"inkscape":@"/owned/inkscape",@"saved_inkscape_missing":@YES,@"repair_kind":@"inkscape",@"clients":@[@{@"name":@"codex",@"binding":@{@"status":@"selected"}}]}];
    require(!manager.inkscape && !manager.installButton.enabled,@"missing engine silently changed to detected fallback");
    manager.inkscape=@"/owned/inkscape";[manager changeOptions:manager.inkscapeLabel];[manager install:nil];
    require([manager.lastRequest[@"inkscape_changed"] boolValue] && ![manager.lastRequest[@"workspace_changed"] boolValue],@"explicit app repair lost or unrelated workspace replaced");
    [manager applyInspection:@{@"state":@"damaged",@"repair_kind":@"launcher",@"installed":@{@"bootstrap_damaged":@YES,@"runtime_build":@"newer"},@"workspace":@"/owned/current",@"inkscape":@"/owned/inkscape",@"clients":@[@{@"name":@"claude",@"available":@YES,@"binding":@{@"status":@"selected"}}]}];
    manager.updateAvailable=YES;[manager refreshControls];[manager install:nil];
    for(NSButton *button in manager.updateButtons)require(!button.enabled,@"damaged launcher offers a component update");
    require([manager.installButton.title isEqual:@"Review repair"] && [manager.lastRequest[@"repair_only"] isEqual:@YES] &&
            [manager.lastRequest[@"clients"] count]==0 && ![manager.lastRequest[@"install_skills"] boolValue] &&
            [manager.lastRequest[@"expected_connected"] count]==0,@"launcher repair must preserve existing clients and skills");
    require([[manager installationReview:@{@"installed":installed,@"repair_only":@YES}] containsString:@"without changing your versions"],@"repair summary hides version policy");
    NSMutableDictionary *prepared=[@{@"state":@"prepared",@"preparation_id":NSUUID.UUID.UUIDString,@"configure_only":@NO} mutableCopy];
    require(![manager matchesInstallationRequest:prepared],@"full installation accepted as repair");
    prepared[@"repair_only"]=@YES;
    require([manager matchesInstallationRequest:prepared],@"matching repair rejected");
    manager.managerOutcome=@"updated";manager.inspectingRepair=YES;
    [manager applyInspection:@{@"state":@"installed",@"repair_kind":@"inkscape",@"installed":installed,@"manager_update_recovered":@YES,@"clients":@[]}];
    require(!manager.managerPage && !manager.inspectingRepair && [manager.state isEqual:@"damaged"],@"an old update outcome prevented repair");
    manager.managerOutcome=nil;
    [manager applyInspection:@{@"state":@"damaged",@"profile_present":@YES,@"repair_kind":@"unavailable",@"clients":@[],@"candidates":@[]}];
    manager.lastArguments=nil;[manager install:nil];
    require(manager.hasInstallation && !manager.installButton.enabled && !manager.lastArguments,@"damaged profile entered fresh installation");
    [manager applyInspection:@{@"state":@"installed",@"installed":installed,@"recovery_required":@YES,@"removal_recovery_required":@YES,@"clients":@[]}];
    [manager recover:nil];
    require(!manager.installButton.enabled && !manager.recoverButton.hidden && [manager.lastArguments isEqual:@[@"uninstall"]],
            @"interrupted removal must offer a read-only recovery review before any other changes");
    [manager applyInspection:@{@"state":@"damaged",@"recovery_required":@YES,@"clients":@[],@"candidates":@[]}];
    require(!manager.workspace && !manager.installButton.enabled,@"recovery reused a different workspace or enabled install");
    require(manager.checkButton.enabled && !manager.rollbackButton.enabled && !manager.recoverButton.hidden,@"interrupted installation hides recovery or independent Manager check");
    NSDictionary *managerUpdate=@{@"manager_update_available":@YES,@"manager_available":@{@"tag":@"v100.0.0",@"manager_build":@"manager-new",@"bootstrap":@{@"build_id":@"bootstrap-new"}}};
    [manager applyManagerCheck:managerUpdate error:nil generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
    require(manager.managerOffer!=nil && !manager.managerUpdateButton.enabled,@"unfinished recovery must hold the Manager offer");
    [manager applyCheck:nil error:@"launcher upgrade required" generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
    require(manager.managerOffer!=nil && !manager.managerUpdateButton.enabled,@"recovery gate bypassed by a component error");
    manager.recoveryRequired=NO;
    [manager applyCheck:nil error:@"launcher upgrade required" generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
    require(manager.managerOffer!=nil && manager.managerUpdateButton.enabled && [manager.available.stringValue containsString:@"launcher upgrade required"],@"accepted runtime compatibility failure hides Manager update");
    [manager updateManager:nil];require([manager.lastArguments.firstObject isEqual:@"manager-online-prepare"],@"Manager action bypasses verified staging");
    NSUInteger oldGeneration=manager.generation;[manager invalidateCheck];
    [manager applyManagerCheck:managerUpdate error:nil generation:oldGeneration installation:manager.installation channel:manager.channel.indexOfSelectedItem];require(manager.managerOffer==nil,@"stale Manager offer accepted after review/context invalidation");
    for(NSString *error in @[@"offline",@"The request timed out."]){[manager applyManagerCheck:nil error:error generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];require(manager.managerOffer==nil && !manager.managerUpdateButton.enabled,@"failed Manager check keeps stale action");}
    manager.preparation=@"review";[manager applyManagerCheck:managerUpdate error:nil generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];require(manager.managerOffer==nil,@"Manager reply replaces prepared review");manager.preparation=nil;
    [manager applyManagerCheck:managerUpdate error:nil generation:manager.generation installation:@"/different-root" channel:manager.channel.indexOfSelectedItem];require(manager.managerOffer==nil,@"Manager reply crosses installation");
    [manager applyManagerCheck:managerUpdate error:nil generation:manager.generation installation:manager.installation channel:1-manager.channel.indexOfSelectedItem];require(manager.managerOffer==nil,@"Manager reply crosses channel");
    manager.managerOffer=nil;manager.repairRequired=NO;[manager showSettings:nil];
    require(identifiedView(manager.managerPanel,@"component-summary")==nil,@"build table leaked into the update summary");
    require([manager.pageManagerAction.title isEqual:@"Try again"],[NSString stringWithFormat:@"settings lacks read-only check action (%@ %@)",manager.pageManagerAction.title,[(NSTextField *)identifiedView(manager.managerPanel,@"update-status") stringValue]]);
    [manager applyManagerCheck:managerUpdate error:nil generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
    require([manager.pageManagerAction.title isEqual:@"Review updates…"] && manager.pageManagerAction.enabled,@"accepted discovery leaves stale visible action");
    NSDictionary *currentManager=@{@"manager_update_available":@NO,@"manager_installed":@{@"InkscapeMCPDistribution":@"v0.1.12"}};
    [manager applyManagerCheck:currentManager error:nil generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
    require([manager.pageManagerAction.title isEqual:@"Check now"],@"no-update response leaves misleading Review action");
    // Cancel restores a usable offer immediately, but never retains activation consent.
    NSDictionary *review=@{@"preparation_id":@"saved-id",@"review_id":@"reviewed-hash",@"manager_application":@"/owned/Applications/Manager.app",@"baseline_healthy":@YES,@"installed_manager":@{@"InkscapeMCPDistribution":@"v1.0.0",@"InkscapeMCPBuildID":@"manager-old",@"InkscapeMCPRevision":@"old-revision"},@"target_manager":@{@"tag":@"v2.0.0",@"manager_build":@"manager-new",@"manager_revision":@"new-revision",@"publisher":@"publisher",@"bootstrap":@{@"build_id":@"bootstrap-new",@"source_revision":@"new-source",@"executable":@{@"sha256":@"full-target-hash"}},@"launcher_version":@2,@"text_interface":@1,@"helper_protocol":@5,@"component_format":@1},@"bootstrap_changes":@[@{@"destination":@"/owned/custom profile/bin/inkscape-mcp",@"from":@{@"sha256":@"full-before-hash"},@"to":@{@"sha256":@"full-after-hash"}}]};
    manager.reviewOffer=managerUpdate[@"manager_available"];[manager invalidateCheck];[manager presentManagerReview:review];
    require([manager.managerPage isEqual:@"review"] && manager.pagePrimary.enabled && manager.connectionScroll.hidden,@"review is not a separate page");
    require([[manager reviewDetails] containsString:@"full-before-hash"] && [[manager reviewDetails] containsString:@"full-after-hash"],@"exact changes lose full identities");
    [manager applyManagerCheck:managerUpdate error:nil generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
    require(manager.managerOffer==nil && manager.managerReview==review,@"background check replaces consent context");
    [manager cancelManagerReview:nil];
    require([manager.lastArguments isEqual:@[@"manager-online-cancel",@"--preparation",@"saved-id"]] && !manager.managerReview,@"Cancel must revoke the exact preparation");
    TestManager *closing=[TestManager new];
    closing.managerReview=review;
    require([closing applicationShouldTerminate:NSApp]==NSTerminateCancel && closing.quitAfterDiscard &&
        [closing.lastArguments isEqual:manager.lastArguments],@"quitting online review must wait for cancellation");
    closing.quitAfterDiscard=NO;
    for(NSNumber *online in @[@NO,@YES]){
        NSString *pendingID=NSUUID.UUID.UUIDString;
        NSDictionary *pending=@{@"preparation_id":pendingID,@"online":online};
        require([closing handlePendingUpdate:@{@"manager_ready":online,@"pending_manager_update":pending}] &&
            [closing.lastArguments isEqual:@[online.boolValue ? @"manager-online-cancel" : @"manager-cancel",@"--preparation",pendingID]] &&
            closing.retryRelocation!=online.boolValue,@"discard must target the pending stage before restarting inspection or installation");
    }
    [closing discardManagerPreparation:review online:NO];
    require([closing.lastArguments isEqual:@[@"manager-cancel",@"--preparation",@"saved-id"]] &&
        [closing applicationShouldTerminate:NSApp]==NSTerminateNow,@"offline cancellation must target the local stage");
    [manager finishCancelledReview];
    require([manager.managerPage isEqual:@"settings"] && manager.managerReview==nil && manager.managerOffer!=nil && manager.pagePrimary.enabled && manager.managerUpdateButton.enabled && manager.activatedReview==nil,@"Cancel leaves stale offer or activation consent");
    require([manager.availableManager[@"tag"] isEqual:manager.managerOffer[@"tag"]],@"cancel hid the restored offer in Versions");
    [manager updateManager:nil];require([manager.lastArguments.firstObject isEqual:@"manager-online-prepare"],@"retry after Cancel skips preparation");
    [manager presentManagerReview:review];[manager confirmManagerReview:nil];
    require(manager.activatedReview==review && manager.managerReview==nil,@"confirmation is not bound to the displayed plan");
    manager.activatedReview=nil;[manager presentManagerReview:review];[manager changeOptions:manager.channel];[manager confirmManagerReview:nil];
    require(manager.activatedReview==nil,@"context change keeps stale consent");
    [manager startupManagerFailed:@"Actual startup acknowledgment failed"];require([manager.lastArguments.firstObject isEqual:@"install-inspect"],@"startup failure does not inspect recovery state");
    [manager applyInspection:@{@"state":@"damaged",@"recovery_required":@YES,@"manager_recovery_required":@YES,@"manager_update_error":@"Owned Manager recovery details",@"clients":@[],@"candidates":@[]}];
    require([manager.managerPage isEqual:@"recovery"] && [manager.pageSecondary.title isEqual:@"Back to connection"] && [manager.pagePrimary.title isEqual:@"Recover Manager"],@"Manager recovery is hidden in a generic footer");
    [manager applyInspection:@{@"state":@"installed",@"installed":installed,@"manager_update_recovered":@YES,@"clients":@[],@"candidates":@[]}];
    require([manager.managerOutcome isEqual:@"restored"] && [manager.managerPage isEqual:@"settings"],@"verified restoration loses its outcome");
    manager.rollbackAvailable=YES;manager.recoveryRequired=NO;[manager refreshControls];
    manager.lastArguments=@[@"before-rollback"];[manager rollbackFromSettings:nil];
    require([manager.lastArguments.firstObject isEqual:@"before-rollback"] && [manager.managerPage isEqual:@"settings"],@"cancelled rollback changed files or navigated away");
    manager.approveRollback=YES;[manager rollbackFromSettings:nil];
    require(manager.managerPage==nil && [manager.lastArguments.firstObject isEqual:@"rollback"],@"rollback result or failure would be hidden behind Settings");
    NSMutableDictionary *newVersions=[installed mutableCopy];newVersions[@"runtime_build"]=@"runtime-after-rollback";[manager showInstalled:newVersions];[manager showSettings:nil];
    require([manager.installedComponents[@"runtime_build"] isEqual:@"runtime-after-rollback"],@"Settings keeps an old snapshot after component operations");
    [manager startupManagerFailed:@"Original startup failure"];[manager startupInspectionFailed:@"Inspection timed out"];
    require([manager.managerPage isEqual:@"error"] && [manager.managerFailure containsString:@"Original startup failure"] && [manager.managerFailure containsString:@"Inspection timed out"],@"inspection timeout hides the original startup failure");
    manager.lastArguments=@[@"navigation-marker"];[manager backToSettings:nil];
    require([manager.managerPage isEqual:@"settings"] && [manager.lastArguments.firstObject isEqual:@"navigation-marker"],@"Back to settings retries a persistently failing inspection");
    [manager backToConnection:nil];require(manager.managerPage==nil,@"inspection failure traps navigation away from Advanced");
    [manager failManagerUpdate:@"Persistent inspection failure"];[manager retryManagerInspection:nil];require([manager.lastArguments.firstObject isEqual:@"install-inspect"],@"explicit inspection retry is not separate from navigation");
    manager.managerOutcome=@"updated";[manager applyInspection:@{@"state":@"installed",@"installed":installed,@"manager_update_recovered":@NO,@"clients":@[],@"candidates":@[]}];
    require([manager.managerOutcome isEqual:@"updated"],@"superseded recovery receipt replaces successful update outcome");
    NSString *originalRoot=manager.installation;manager.installation=@"/owned/another-installation";manager.managerWarning=@"Old root warning";
    [manager applyInspection:@{@"state":@"not_installed",@"clients":@[],@"candidates":@[]}];
    require(!manager.managerOutcome && !manager.managerWarning && !manager.managerPage,@"completion crosses installation roots");
    manager.installation=originalRoot;[manager applyInspection:@{@"state":@"installed",@"installed":installed,@"clients":@[],@"candidates":@[]}];
    [manager failManagerUpdate:@"A long permission failure remains available in the scrollable content instead of being truncated in the footer."];
    require([manager.managerPage isEqual:@"error"] && [manager.pagePrimary.title isEqual:@"Back to settings"],@"permission failure offers generic destructive retry");
    for(NSString *page in @[@"preparing",@"handoff",@"review",@"recovery",@"error",@"settings"]){
        manager.managerReview=[page isEqual:@"review"] ? review : nil;
        [manager showManagerPage:page];[manager.window setContentSize:NSMakeSize(620,600)];[manager.window.contentView layoutSubtreeIfNeeded];
        require(NSContainsRect(manager.window.contentView.bounds,[manager.pagePrimary convertRect:manager.pagePrimary.bounds toView:manager.window.contentView]),@"update primary action leaves minimum window");
        require(manager.pagePrimary.enabled==![@[@"preparing",@"handoff"] containsObject:page],@"preparing or handoff exposes an active confirmation");
    }
    manager.managerReview=nil;[manager backToConnection:nil];
    // Full technical values and copy actions never depend on the truncated overview.
    NSString *fullHash=@"1b1b8f3b65f5378ac0df75dd8218e7d2c8a2fe82";
    NSString *content=@"1bb8fc45fd410e26";NSString *runtimeBuild=@"a96273694fbec91a";
    NSString *longPath=[@"/owned" stringByAppendingString:[@"/a long directory with spaces" stringByPaddingToLength:800 withString:@"/a long directory with spaces" startingAtIndex:0]];
    manager.installation=longPath;manager.testPasteboard=[NSPasteboard pasteboardWithUniqueName];
    [manager showInstalled:@{@"distribution":@"combined-pair",@"runtime_distribution":@"bundled",@"runtime_build":runtimeBuild,@"runtime_revision":fullHash,@"instructions_content":content,@"instructions_version":fullHash,@"launcher_build":@"6da567f34a7f2858",@"launcher_version":@2}];
    [manager invalidateCheck];manager.managerOutcome=nil;manager.managerWarning=nil;
    [manager showSettings:nil];
    NSButton *automatic=(NSButton *)identifiedView(manager.managerPanel,@"check-on-launch");
    require(automatic && automatic.state==NSControlStateValueOn,@"expected automatic checks on first launch");
    automatic.state=NSControlStateValueOff;[manager toggleChecksOnOpen:automatic];
    TestManager *reopen=[TestManager new];[reopen buildWindow];
    [reopen applyInspection:@{@"state":@"installed",@"installed":installed,@"workspace":@"/owned/drawings",@"inkscape":@"/owned/inkscape",@"clients":@[],@"candidates":@[]}];
    require(!reopen.checksOnOpen && !reopen.checksStarted && [reopen.managerPage isEqual:@"settings"],@"disabled checks made a request on launch");
    [reopen settingsPrimary:nil];require(reopen.checksStarted==1,@"manual check is unavailable when automatic checks are off");
    NSDictionary *same=@{@"reason":@"Already installed",@"changes":@NO};
    NSDictionary *noUpdate=@{@"update_available":@NO,@"plan":@{@"release":@"v0.1.12",@"runtime":same,@"instructions":same}};
    NSDictionary *candidate=@{@"manager_update_available":@NO,@"manager_available":NSNull.null,
                              @"manager_installed":@{@"InkscapeMCPDistribution":@"local-candidate"}};
    void (^connectionReply)(NSDictionary *,NSString *)=^(NSDictionary *answer,NSString *failure){
        [reopen applyCheck:answer error:failure generation:reopen.generation installation:reopen.installation channel:reopen.channel.indexOfSelectedItem];
    };
    void (^managerReply)(NSDictionary *)=^(NSDictionary *answer){
        [reopen applyManagerCheck:answer error:nil generation:reopen.generation installation:reopen.installation channel:reopen.channel.indexOfSelectedItem];
    };
    NSString *(^heading)(void)=^{return [(NSTextField *)identifiedView(reopen.managerPanel,@"update-status") stringValue];};
    connectionReply(noUpdate,nil);managerReply(candidate);
    require([heading() isEqual:@"Your connection is up to date"] && !reopen.managerOffer && !reopen.managerUpdateButton.enabled,@"a local Manager is misreported as a failed check");
    require([reopen.managerAvailable.stringValue containsString:@"manually"],@"setup claims that the local Manager matched a release");
    for(NSAppearanceName appearance in @[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]){
        reopen.window.appearance=[NSAppearance appearanceNamed:appearance];
        NSView *content=reopen.window.contentView;[content layoutSubtreeIfNeeded];
        require(NSEqualSizes(content.bounds.size,NSMakeSize(680,600)),@"initial content size must match the approved update boards before resizing");
        captureView(content,[appearance isEqual:NSAppearanceNameAqua] ? @"launch-light.png" : @"launch-dark.png");
    }
    [reopen versions:nil];
    [reopen.window.contentView layoutSubtreeIfNeeded];
    captureView(reopen.window.contentView,@"launch-versions.png");
    require([[(NSTextField *)[reopen availableApplication:NO] stringValue] isEqual:@"Manual update"] &&
            [[(NSTextField *)[reopen availableApplication:YES] stringValue] isEqual:@"With Manager"],@"local Manager or launcher comparison is misleading");
    [reopen backToSettings:nil];
    for(id missing in @[NSNull.null,@{},@{@"runtime":same},@{@"runtime":same,@"instructions":NSNull.null},
                        @{@"runtime":@{},@"instructions":same},@{@"runtime":@{@"changes":@YES},@"instructions":same}]){
        connectionReply(@{@"update_available":@NO,@"plan":missing},nil);
        require([reopen.pageManagerAction.title isEqual:@"Try again"],@"an incomplete or contradictory component check appears successful");
    }
    connectionReply(@{@"update_available":@NO},nil);
    require([reopen.pageManagerAction.title isEqual:@"Try again"],@"a missing update plan appears successful");
    connectionReply(nil,@"offline");
    require([reopen.pageManagerAction.title isEqual:@"Try again"],@"a local Manager hides a failed online check");
    connectionReply(available,nil);
    require([heading() isEqual:@"Update available"] && !reopen.managerOffer && reopen.updateAvailable,@"a local Manager hides connection updates");
    connectionReply(@{@"update_available":@NO,@"plan":@{@"runtime":@{@"changes":@NO,@"manual_update":@YES},@"instructions":same}},nil);
    require([heading() isEqual:@"No updates available"] && [[(NSTextField *)[reopen availableComponent:@"runtime"] stringValue] isEqual:@"Manual update"],@"a manually managed Runtime is reported as current");
    connectionReply(noUpdate,nil);
    managerReply(@{@"manager_update_available":@NO,@"manager_installed":@{@"InkscapeMCPDistribution":@"invalid"}});
    require([reopen.pageManagerAction.title isEqual:@"Try again"],@"an invalid release tag was silently treated as local");
    managerReply(candidate);
    require([heading() isEqual:@"Your connection is up to date"],@"repairing a failed Manager check did not clear the warning");
    reopen.otherManagerApplication=@"/Applications/Inkscape MCP Manager.app";
    [reopen showSettings:nil];
    require([heading() isEqual:@"Your connection is up to date"] && [reopen.pageManagerAction.title isEqual:@"Check again"],@"a second app is not an update failure");
    [reopen versions:nil];
    NSTextField *other=(NSTextField *)identifiedView(reopen.managerPanel,@"other-manager");
    require([other.stringValue containsString:reopen.otherManagerApplication],@"Versions hides the other Manager location");
    reopen.otherManagerApplication=nil;[reopen renderManagerPage];
    require(!identifiedView(reopen.managerPanel,@"other-manager"),@"outdated Manager location is still displayed");
    [reopen.window orderOut:nil];
    automatic.state=NSControlStateValueOn;[manager toggleChecksOnOpen:automatic];
    NSMutableArray *checks=[NSMutableArray new];
    for(NSString *name in @[@"installation",@"inkscape",@"workspace",@"launcher",@"runtime",@"signature",@"receipt",@"mcp",@"codex",@"claude"])
        [checks addObject:@{@"name":name,@"status":[name isEqual:@"claude"] ? @"skipped" : @"ok"}];
    NSDictionary *healthy=managerConnectionSummary(@{@"status":@"ok",@"checks":checks});
    require([healthy[@"status"] isEqual:@"ok"],@"verified connection lost");
    NSWindow *diagnostics=[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,460,222) styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
    [manager showConnectionSummary:healthy inSheet:diagnostics];
    [diagnostics.contentView layoutSubtreeIfNeeded];captureView(diagnostics.contentView,@"diagnostics.png");
    require(!identifiedView(diagnostics.contentView,@"repair-connection"),@"healthy connection offers a repair");
    [manager showConnectionSummary:managerConnectionSummary(@{@"status":@"error",@"checks":@[@{@"name":@"inkscape",@"status":@"error"}]}) inSheet:diagnostics];
    [diagnostics.contentView layoutSubtreeIfNeeded];
    require(identifiedView(diagnostics.contentView,@"repair-connection")!=nil,@"missing Inkscape lacks repair route");
    captureView(diagnostics.contentView,@"repair.png");
    require([managerConnectionSummary(nil)[@"status"] isEqual:@"unavailable"],@"unavailable diagnostics appear healthy");
    require([managerConnectionSummary(@{@"status":@"error",@"checks":@[@{@"name":@"installation",@"status":@"error"}]})[@"status"] isEqual:@"error"],@"missing installation is a success");
    require([manager releaseNotesURL:@"v0.1.12"] && ![manager releaseNotesURL:@"../other"] && ![manager releaseNotesURL:@"https://example.com"],@"release notes accept arbitrary destinations");
    [manager applyCheck:noUpdate error:nil generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
    [manager applyManagerCheck:nil error:@"Offline" generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
    require([manager.pageManagerAction.title isEqual:@"Try again"],@"a partial failure looks up to date");
    for(NSNumber *offer in @[@NO,@YES]){
        [manager applyManagerCheck:offer.boolValue ? managerUpdate : currentManager error:nil generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
        [manager applyCheck:offer.boolValue ? available : noUpdate error:nil generation:manager.generation installation:manager.installation channel:manager.channel.indexOfSelectedItem];
        NSTextField *label=(NSTextField *)identifiedView(manager.managerPanel,@"update-status");
        require([label.stringValue isEqual:offer.boolValue ? @"Updates available" : @"You’re up to date"],@"independent updates did not converge");
        for(NSAppearanceName appearance in @[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]){
            manager.window.appearance=[NSAppearance appearanceNamed:appearance];
            for(NSNumber *width in @[@620,@680,@800]){
                [manager.window setContentSize:NSMakeSize(width.doubleValue,width.intValue==800 ? 812 : 600)];[manager.window.contentView layoutSubtreeIfNeeded];
                for(NSButton *button in @[manager.pageManagerAction,manager.pagePrimary,manager.pageSecondary]){
                    NSRect rect=[button convertRect:button.bounds toView:manager.window.contentView];
                    require(NSContainsRect(manager.window.contentView.bounds,rect),@"updates action leaves window");
                    require(button.alignment==NSTextAlignmentCenter,@"button title is not centered");
                }
                if(width.intValue==680)captureView(manager.window.contentView,[NSString stringWithFormat:@"updates-%@-%@.png",offer.boolValue ? @"available" : @"current",[appearance isEqual:NSAppearanceNameAqua] ? @"light" : @"dark"]);
            }
        }
    }
    manager.updateHistory=@[@{@"component":@"Runtime",@"from":@"v0.1.11",@"to":@"v0.1.12",@"when":@1795000000,@"time_source":@"record_modified"}];
    [manager versions:nil];
    for(NSString *name in @[@"version-summary",@"toggle-components",@"uninstall-connection",@"restore-previous-version"])
        require(identifiedView(manager.managerPanel,name)!=nil,@"Versions must show a summary and the management actions");
    require(!identifiedView(manager.managerPanel,@"component-summary"),@"technical details must start collapsed");
    [manager uninstallConnection:nil];
    require([manager.lastArguments isEqual:@[@"uninstall"]],@"removal must start with a read-only review");
    NSString *token=[@"a" stringByPaddingToLength:64 withString:@"a" startingAtIndex:0];
    NSMutableDictionary *removalPlan=[@{@"review_id":token,@"uninstalled":@NO,@"installation":manager.installation,
        @"archive":@"/private/test",@"clients":@[@"codex"],@"client_paths":@[@"/private/config.toml"],@"skills":@[],@"preserved_clients":@[],
        @"preserved_skills":@[],@"active_connections":@NO,@"can_apply":@YES} mutableCopy];
    [manager finishRemovalStep:removalPlan arguments:manager.lastArguments];
    require([manager.lastArguments isEqual:@[@"uninstall"]],@"cancelling removal must not invoke the helper again");
    manager.approveRemoval=YES;
    [manager finishRemovalStep:removalPlan arguments:manager.lastArguments];
    require([manager.lastArguments isEqual:@[@"uninstall",@"--preparation",token]],@"approval must bind the reviewed profile");
    removalPlan[@"recovery_required"]=@YES;
    NSAlert *recovery=[manager removalPrompt:removalPlan];
    require(!recovery.showsSuppressionButton && [recovery.buttons[1].title isEqual:@"Restore connection"],@"recovery offered uninstall");
    removalPlan[@"review_id"]=@"invalid";
    require(![manager validRemovalReview:removalPlan],@"malformed removal token accepted");
    [manager toggleComponents:nil];
    NSMutableSet *values=[NSMutableSet new];
    for(NSView *v in descendants(manager.managerPanel))if([v isKindOfClass:NSTextField.class])[values addObject:((NSTextField *)v).stringValue];
    require([values containsObject:@"v0.1.11 → v0.1.12"] && [values containsObject:@"Build 87651234"] && [values containsObject:@"Content 11223344"],@"history or available versions are missing");
    require([[[manager releaseNotesURL:@"v99.0.0"] absoluteString] isEqual:@"https://github.com/P1oN/inkscape-mcp-server/releases/tag/v99.0.0"],@"release notes went to a different target");
    require([[manager shortIdentity:fullHash] isEqual:@"1b1b8f3b"],@"overview does not use the approved eight-character preview");
    require([[manager shortIdentity:nil] isEqual:@"Not recorded"],@"missing build metadata becomes a fake abbreviated identity");
    require([[manager runtimeOrigin] isEqual:@"Bundled"],@"runtime incorrectly inherits the combined pair version");
    NSView *overview=identifiedView(manager.managerPanel,@"component-summary");require(overview!=nil,@"compact component overview is missing");
    for(NSView *view in descendants(overview))if([view isKindOfClass:NSTextField.class])require(![((NSTextField *)view).stringValue containsString:fullHash],@"full revision leaked back into the overview");
    NSTextField *compactPath=(NSTextField *)identifiedView(manager.managerPanel,@"compact-manager-path");
    require(compactPath.maximumNumberOfLines==1 && [compactPath.toolTip isEqual:NSBundle.mainBundle.bundlePath],@"overview app path is not compact or loses its full value");
    for(NSAppearanceName appearance in @[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]){
        manager.window.appearance=[NSAppearance appearanceNamed:appearance];
        for(NSNumber *width in @[@620,@800]){
            [manager.window setContentSize:NSMakeSize(width.doubleValue,840)];[manager.window.contentView layoutSubtreeIfNeeded];
            for(NSView *view in descendants(overview))if([view isKindOfClass:NSTextField.class])require(NSContainsRect(overview.bounds,[view.superview convertRect:[view alignmentRectForFrame:view.frame] toView:overview]),[NSString stringWithFormat:@"compact label %@ frame %@ leaves grid %@",((NSTextField *)view).stringValue,NSStringFromRect([view convertRect:view.bounds toView:overview]),NSStringFromRect(overview.bounds)]);
        }
        captureView(manager.window.contentView,[appearance isEqual:NSAppearanceNameAqua] ? @"settings-light.png" : @"settings-dark.png");
    }
    [manager showTechnicalDetails:nil];NSWindow *details=manager.detailsWindow;
    require(details!=nil && [manager.managerPage isEqual:@"versions"],@"technical details unexpectedly navigates away from Settings");
    [manager showTechnicalDetails:nil];require(manager.detailsWindow==details,@"technical details opened twice");
    NSMutableArray<ManagerCopyButton *> *copies=[NSMutableArray new];ManagerCopyButton *instructionsCopy=nil,*pathCopy=nil,*allCopy=nil;
    for(NSView *view in descendants(details.contentView))if([view isKindOfClass:ManagerCopyButton.class]){
        ManagerCopyButton *button=(ManagerCopyButton *)view;[copies addObject:button];
        if([button.clipboardValue containsString:content] && [button.normalTitle isEqual:@"Copy"])instructionsCopy=button;
        if([button.clipboardValue isEqual:longPath])pathCopy=button;
        if([button.normalTitle isEqual:@"Copy all details"])allCopy=button;
    }
    require(copies.count==10 && instructionsCopy && pathCopy && allCopy,@"details do not expose all individual values and Copy all");
    [instructionsCopy performClick:nil];
    NSString *copied=[manager.testPasteboard stringForType:NSPasteboardTypeString];
    require([copied containsString:content] && [copied containsString:fullHash] && [instructionsCopy.title isEqual:@"Copied ✓"],@"Copy loses the complete instructions identity or feedback");
    [pathCopy performClick:nil];require([[manager.testPasteboard stringForType:NSPasteboardTypeString] isEqual:longPath],@"Copy changes a full path or adds display line breaks");
    [allCopy performClick:nil];copied=[manager.testPasteboard stringForType:NSPasteboardTypeString];
    require([copied containsString:runtimeBuild] && [copied containsString:fullHash] && [copied containsString:longPath],@"Copy all drops full build, revision or path values");
    NSScrollView *detailScroll=nil;for(NSView *view in details.contentView.subviews)if([view isKindOfClass:NSScrollView.class])detailScroll=(NSScrollView *)view;
    require(detailScroll!=nil,@"technical details lack a scrollable body");
    for(NSAppearanceName appearance in @[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]){
        details.appearance=[NSAppearance appearanceNamed:appearance];
        for(NSNumber *style in @[@(NSScrollerStyleLegacy),@(NSScrollerStyleOverlay)]){
        detailScroll.scrollerStyle=style.integerValue;
        for(NSNumber *width in @[@480,@700]){
            [details setContentSize:NSMakeSize(width.doubleValue,744)];[details.contentView layoutSubtreeIfNeeded];
            for(NSView *view in descendants(details.contentView)){
                if([view.identifier isEqual:@"technical-value"]){
                    NSTextField *text=(NSTextField *)view;
                    NSLineBreakMode wrapping=text.stringValue.isAbsolutePath ? NSLineBreakByWordWrapping : NSLineBreakByCharWrapping;
                    require(text.selectable && text.maximumNumberOfLines==0 && text.lineBreakMode==wrapping,@"full technical value is clipped instead of wrapping");
                    require(text.stringValue.length<40 || NSWidth(text.frame)>100,[NSString stringWithFormat:@"technical field %@ has frame %@, row %@",text.accessibilityLabel,NSStringFromRect(text.frame),NSStringFromRect(text.superview.frame)]);
                    CGFloat required=[text.cell cellSizeForBounds:NSMakeRect(0,0,NSWidth(text.bounds),10000)].height;
                    require(NSHeight(text.bounds)+1>=required,@"wrapped technical value loses visible lines");
                }
                if([view isKindOfClass:ManagerCopyButton.class]){
                    NSRect frame=[view convertRect:view.bounds toView:details.contentView];
                    require(NSMinX(frame)>=0 && NSMaxX(frame)<=NSWidth(details.contentView.bounds),@"Copy leaves the narrow details sheet");
                    if([((ManagerCopyButton *)view).normalTitle isEqual:@"Copy"]){
                        NSRect aligned=[view.superview convertRect:[view alignmentRectForFrame:view.frame] toView:details.contentView];
                        NSRect row=[view.superview convertRect:view.superview.bounds toView:details.contentView];
                        require(fabs(NSMaxX(aligned)-NSMaxX(row))<1,@"field Copy buttons do not share the content trailing edge");
                    }
                }
            }
        }
        }
        captureView(details.contentView,[appearance isEqual:NSAppearanceNameAqua] ? @"details-light.png" : @"details-dark.png");
    }
    NSDate *feedbackDeadline=[NSDate dateWithTimeIntervalSinceNow:2.1];while(feedbackDeadline.timeIntervalSinceNow>0)[NSRunLoop.currentRunLoop runMode:NSDefaultRunLoopMode beforeDate:feedbackDeadline];
    require([instructionsCopy.title isEqual:@"Copy"] && [allCopy.title isEqual:@"Copy all details"],@"copy feedback does not restore the original button titles");
    [manager closeExactChanges:nil];require(manager.detailsWindow==nil && [manager.managerPage isEqual:@"versions"],@"Done loses the Settings context");
    [manager.testPasteboard releaseGlobally];manager.testPasteboard=nil;
    manager.installation=originalRoot;manager.installedComponents=nil;manager.state=@"damaged";
    require([[[manager technicalFields][1] objectForKey:@"value"] isEqual:@"Not verified"],@"damaged installation invents absent component identities");
    manager.state=@"not_installed";require([[[manager technicalFields][1] objectForKey:@"value"] isEqual:@"Not installed"],@"fresh installation invents installed component identities");
    [manager backToConnection:nil];
    manager.advancedButton.state=NSControlStateValueOn;[manager toggleAdvanced:nil];
    [manager setPath:@"/owned/a deliberately long workspace directory with spaces/another long directory/drawings" label:manager.workspaceLabel];
    [manager.window setContentSize:NSMakeSize(620,600)];
    for(NSAppearanceName appearance in @[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]){
        manager.window.appearance=[NSAppearance appearanceNamed:appearance];
        NSView *content=manager.window.contentView;[content layoutSubtreeIfNeeded];
        require(NSContainsRect(content.bounds,[manager.installButton convertRect:manager.installButton.bounds toView:content]),@"primary action leaves the smallest window");
        require(NSContainsRect(content.bounds,[manager.status convertRect:manager.status.bounds toView:content]),@"status leaves the smallest window");
        NSRect path=[manager.workspaceLabel convertRect:manager.workspaceLabel.bounds toView:content];
        require(NSMinX(path)>=0 && NSMaxX(path)<=NSWidth(content.bounds),@"long path overflows the window");
    }
    manager.installedComponents=installed;manager.hasInstallation=YES;manager.updateAvailable=YES;
    manager.updateHistory=@[@{}];[manager selectPath:@"/owned/new-installation"];
    require(!manager.inspected && !manager.installedComponents && !manager.updateHistory && !manager.updateAvailable,@"unverified path inherits a previous profile");
    [manager reviewConnection:nil];require([manager.lastArguments.firstObject isEqual:@"install-inspect"],@"incomplete inspection permits an update");
    [manager.window orderOut:nil];fprintf(stdout,"Manager UI state and action routing passed\n");
    return 0;
}}
