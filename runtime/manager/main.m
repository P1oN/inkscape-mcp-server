#import <Cocoa/Cocoa.h>
#import "task_io.h"

static NSDictionary *managerResponse(NSData *data) {
    id value=data.length ? [NSJSONSerialization JSONObjectWithData:data options:NSJSONReadingFragmentsAllowed error:nil] : nil;
    return [value isKindOfClass:NSDictionary.class] ? value : nil;
}

static NSString *managerHome(void) {
    NSString *value=NSProcessInfo.processInfo.environment[@"HOME"];
    return value.isAbsolutePath ? value : NSHomeDirectory();
}

static NSTextField *managerLabel(NSString *text, CGFloat size, NSColor *color) {
    NSTextField *label=[NSTextField wrappingLabelWithString:text];label.font=[NSFont systemFontOfSize:size];label.textColor=color;return label;
}
static NSStackView *managerStack(NSArray<NSView *> *views, NSUserInterfaceLayoutOrientation orientation, CGFloat spacing) {
    NSStackView *stack=[NSStackView stackViewWithViews:views];stack.orientation=orientation;stack.alignment=orientation==NSUserInterfaceLayoutOrientationVertical ? NSLayoutAttributeLeading : NSLayoutAttributeCenterY;stack.spacing=spacing;return stack;
}
static NSView *managerSpacer(void) {
    NSView *view=[NSView new];[view setContentHuggingPriority:1 forOrientation:NSLayoutConstraintOrientationHorizontal];return view;
}
static NSBox *managerCard(NSView *content) {
    NSBox *box=[NSBox new];box.boxType=NSBoxCustom;box.borderColor=NSColor.separatorColor;box.borderWidth=0.5;box.cornerRadius=10;box.fillColor=NSColor.controlBackgroundColor;box.contentViewMargins=NSZeroSize;
    content.translatesAutoresizingMaskIntoConstraints=NO;[box.contentView addSubview:content];
    [NSLayoutConstraint activateConstraints:@[[content.leadingAnchor constraintEqualToAnchor:box.contentView.leadingAnchor constant:16],[content.trailingAnchor constraintEqualToAnchor:box.contentView.trailingAnchor constant:-16],[content.topAnchor constraintEqualToAnchor:box.contentView.topAnchor constant:14],[content.bottomAnchor constraintEqualToAnchor:box.contentView.bottomAnchor constant:-14]]];return box;
}
static void managerFill(NSView *view, NSView *parent) {[view.widthAnchor constraintEqualToAnchor:parent.widthAnchor].active=YES;}

// Keep the centered primary action legible on inactive and dark windows too.
// NSButton still owns keyboard, focus and accessibility behavior.
@interface ManagerUpdateButton : NSButton
@end
@implementation ManagerUpdateButton
- (void)drawRect:(NSRect)dirty {
    NSColor *fill=[NSColor colorWithSRGBRed:0.39 green:0.30 blue:0.82 alpha:1];
    if(!self.enabled)fill=NSColor.systemGrayColor;
    else if(self.highlighted)fill=[fill blendedColorWithFraction:0.16 ofColor:NSColor.blackColor];
    [fill setFill];[[NSBezierPath bezierPathWithRoundedRect:self.bounds xRadius:9 yRadius:9] fill];
    NSDictionary *style=@{NSFontAttributeName:[NSFont systemFontOfSize:15 weight:NSFontWeightSemibold],
        NSForegroundColorAttributeName:NSColor.whiteColor};
    NSSize size=[self.title sizeWithAttributes:style];
    [self.title drawAtPoint:NSMakePoint(round(NSMidX(self.bounds)-size.width/2),
                                      round(NSMidY(self.bounds)-size.height/2)) withAttributes:style];
}
@end

@interface ManagerDocumentView : NSView
@end
@implementation ManagerDocumentView
- (BOOL)isFlipped {return YES;}
@end

@interface ManagerCopyButton : NSButton
@property NSString *clipboardValue;
@property NSString *normalTitle;
@property NSUInteger feedbackGeneration;
@end
@implementation ManagerCopyButton
@end

// Thin native UI. Discovery, verification, preservation and recovery belong to Rust.
@interface Manager : NSObject <NSApplicationDelegate, NSWindowDelegate>
@property NSWindow *window;
@property NSTextField *installed;
@property NSTextField *installationLabel;
@property NSTextField *available;
@property NSTextField *status;
@property NSTextField *statusTitle;
@property NSTextField *summary;
@property NSTextField *clientHint;
@property NSTextField *channelHint;
@property NSImageView *statusIcon;
@property NSBox *advancedCard;
@property NSButton *advancedButton;
@property NSButton *checkButton;
@property NSButton *recoverButton;
@property NSButton *rollbackButton;
@property NSMutableArray<NSButton *> *updateButtons;
@property NSTextField *workspaceLabel;
@property NSTextField *inkscapeLabel;
@property NSPopUpButton *channel;
@property NSButton *previewChannelButton;
@property NSPopUpButton *candidates;
@property NSProgressIndicator *progress;
@property NSMutableArray<NSButton *> *buttons;
@property NSButton *installButton;
@property NSButton *cancelButton;
@property NSButton *codex;
@property NSButton *claude;
@property NSButton *skills;
@property NSString *installation;
@property NSString *workspace;
@property NSString *inkscape;
@property NSString *savedWorkspace;
@property NSString *savedInkscape;
@property BOOL repairRequired;
@property BOOL inspectingRepair;
@property BOOL recoveringRemoval;
@property BOOL removalRecoveryRequired;
@property BOOL discardingAtStartup;
@property BOOL retryRelocation;
@property BOOL inspected;
@property NSString *completionMessage;
@property NSString *legacySource;
@property NSString *preparation;
@property NSString *state;
@property NSString *pendingRuntimeWarning;
@property NSTask *running;
@property BOOL hasInstallation;
@property BOOL recoveryRequired;
@property BOOL rollbackAvailable;
@property BOOL updateAvailable;
@property BOOL configurationChanged;
@property NSArray<NSDictionary *> *clientDiscovery;
@property NSTextField *managerAvailable;
@property NSButton *managerUpdateButton;
@property NSTask *managerCheckTask;
@property NSDictionary *managerOffer;
@property NSTask *checkTask;
@property NSUInteger generation;
@property BOOL startupChecked;
@property NSDictionary *componentCheck;
@property NSDictionary *managerCheckResult;
@property NSString *otherManagerApplication;
@property NSString *componentCheckError;
@property NSString *managerCheckError;
@property NSArray *updateHistory;
@property NSDate *lastUpdateCheck;
@property NSTask *diagnosticTask;
@property NSScrollView *connectionScroll;
@property NSView *connectionStatus;
@property NSView *connectionActions;
@property NSView *managerPanel;
@property NSButton *pagePrimary;
@property NSButton *pageSecondary;
@property NSButton *pageManagerAction;
@property NSTextField *pageProgress;
@property NSString *managerPage;
@property NSDictionary *managerReview;
@property NSDictionary *reviewOffer;
@property NSDictionary *installedComponents;
@property NSString *managerOutcome;
@property NSString *managerFailure;
@property NSString *managerWarning;
@property NSString *managerContextRoot;
@property NSString *startupFailure;
@property BOOL managerFailureBeforeActivation;
@property BOOL managerRecoveryRequired;
@property BOOL quitAfterDiscard;
@property NSString *discardFailure;
@property NSButton *uninstallButton;
@property BOOL componentsExpanded;
@property BOOL removalIncludesApp;
@property id launchBundleID;
@property NSString *repairKind;
@property NSWindow *detailsWindow;
@end
@implementation Manager
#import "update_views.h"
#import "technical_details.h"
#import "updates_home.h"
#import "connection_check.h"
#import "removal.h"
- (NSButton *)button:(NSString *)title action:(SEL)action {
    NSButton *button=[NSButton buttonWithTitle:title target:self action:action];
    button.bezelStyle=NSBezelStyleRounded;
    [self.buttons addObject:button]; return button;
}
- (BOOL)configuring {
    return self.hasInstallation && !self.legacySource && !self.repairRequired;
}
- (BOOL)reviewingUpdate {
    return self.configuring && self.updateAvailable && !self.configurationChanged && !self.preparation;
}
- (void)setPhase:(NSString *)phase message:(NSString *)message {
    self.state=phase; self.status.stringValue=message; self.status.toolTip=message;
    BOOL failed=[phase isEqualToString:@"failed"] || [phase isEqualToString:@"damaged"];
    BOOL busy=self.running!=nil || [phase isEqualToString:@"loading"];
    BOOL setup=!self.hasInstallation && ![phase isEqualToString:@"prepared"];
    self.statusTitle.stringValue=failed ? @"Needs attention" : busy ? @"Working…" : [phase isEqualToString:@"prepared"] ? (self.configuring ? @"Ready to save settings" : self.repairRequired ? @"Ready to repair" : @"Ready to install") : [phase isEqualToString:@"completed"] ? @"All set" : setup ? @"Finish setup" : @"Ready";
    self.statusIcon.image=[NSImage imageWithSystemSymbolName:failed ? @"exclamationmark.circle.fill" : busy ? @"arrow.triangle.2.circlepath" : setup ? @"info.circle.fill" : @"checkmark.circle.fill" accessibilityDescription:self.statusTitle.stringValue];
    self.statusIcon.contentTintColor=failed ? NSColor.systemOrangeColor : busy ? NSColor.secondaryLabelColor : setup ? NSColor.controlAccentColor : NSColor.systemGreenColor;
    [self refreshControls];
}
- (void)refreshControls {
    BOOL idle=self.running==nil;
    for(NSButton *button in self.buttons)button.enabled=idle;
    self.channel.enabled=idle;self.candidates.enabled=idle;
    if(self.preparation)self.installButton.title=self.configuring ? @"Save settings" : self.repairRequired ? @"Repair now" : @"Install now";
    else self.installButton.title=self.reviewingUpdate ? @"Review update" : self.repairRequired ? @"Review repair" : self.configuring ? @"Review changes" : self.legacySource ? @"Review upgrade" : @"Review installation";
    BOOL selected=self.codex.state==NSControlStateValueOn || self.claude.state==NSControlStateValueOn;
    self.installButton.enabled=idle && self.inspected && !self.recoveryRequired && ![self.repairKind isEqual:@"unavailable"] &&
        (self.preparation || self.reviewingUpdate || (self.workspace && self.inkscape && (selected || self.repairRequired)));
    if(self.repairRequired){
        self.codex.enabled=self.claude.enabled=self.skills.enabled=self.channel.enabled=NO;
        for(NSButton *button in self.buttons)if(button.action==@selector(chooseWorkspace:) ||
            (button.action==@selector(chooseInkscape:) && self.savedInkscape))button.enabled=NO;
    }
    self.cancelButton.hidden=self.preparation==nil;self.cancelButton.enabled=idle && self.preparation!=nil;
    self.managerUpdateButton.enabled=idle && !self.recoveryRequired && self.managerOffer!=nil && !self.preparation && !self.managerReview;
    self.checkButton.hidden=NO;self.checkButton.enabled=idle && !self.preparation;
    BOOL components=idle && self.inspected && self.configuring && !self.recoveryRequired && !self.preparation;
    for(NSButton *button in self.updateButtons)button.enabled=components;
    self.rollbackButton.enabled=components && self.rollbackAvailable;
    self.recoverButton.hidden=!self.recoveryRequired && ![@[@"failed",@"damaged"] containsObject:self.state ?: @""];
    self.recoverButton.title=self.removalRecoveryRequired ? @"Restore connection…" : @"Recover / retry";
    self.progress.hidden=idle;[self refreshManagerControls];
    self.channelHint.stringValue=self.channel.indexOfSelectedItem==0 ? @"Stable releases are recommended for everyday use." : @"Prereleases include preview features and may be less stable.";
    NSString *hint=@"Codex uses one shared configuration for the desktop app and CLI.";
    for(NSDictionary *client in self.clientDiscovery){
        BOOL selected=[client[@"name"] isEqualToString:@"codex"] ? self.codex.state==NSControlStateValueOn : self.claude.state==NSControlStateValueOn;
        if(selected && [client[@"error"] isKindOfClass:NSString.class])hint=client[@"error"];
        else if(selected && [client[@"name"] isEqualToString:@"claude"] && ![client[@"available"] boolValue])hint=@"Claude Code was not found. Install it before connecting, or deselect it.";
        if(selected && [client[@"name"] isEqualToString:@"codex"] && client[@"config"]){NSString *explanation=[client[@"error"] isKindOfClass:NSString.class] ? client[@"error"] : client[@"binding"][@"explanation"];hint=[NSString stringWithFormat:@"Codex profile: %@\nConfiguration: %@\n%@",client[@"profile"],client[@"config"],explanation ?: hint];}
    }
    self.clientHint.stringValue=self.configuring ? [hint stringByAppendingString:@" Unchecked clients keep their current registrations."] : hint;
}
- (NSTextField *)pathLabel:(NSString *)path {
    NSTextField *label=[NSTextField labelWithString:path.stringByAbbreviatingWithTildeInPath];label.font=[NSFont systemFontOfSize:12];label.textColor=NSColor.secondaryLabelColor;label.lineBreakMode=NSLineBreakByTruncatingMiddle;label.selectable=YES;label.toolTip=path;
    [label setContentCompressionResistancePriority:250 forOrientation:NSLayoutConstraintOrientationHorizontal];return label;
}
- (void)setPath:(NSString *)path label:(NSTextField *)label {
    label.stringValue=path.stringByAbbreviatingWithTildeInPath;label.toolTip=path;
}
- (NSStackView *)pathRow:(NSTextField *)label button:(NSString *)title action:(SEL)action {
    NSButton *button=[self button:title action:action];[button setContentCompressionResistancePriority:NSLayoutPriorityRequired forOrientation:NSLayoutConstraintOrientationHorizontal];
    return managerStack(@[label,managerSpacer(),button],NSUserInterfaceLayoutOrientationHorizontal,12);
}
- (void)addSection:(NSString *)title content:(NSView *)view to:(NSStackView *)stack {
    NSTextField *heading=managerLabel(title,13,NSColor.labelColor);heading.font=[NSFont systemFontOfSize:13 weight:NSFontWeightSemibold];
    NSStackView *body=managerStack(@[heading,view],NSUserInterfaceLayoutOrientationVertical,10);managerFill(view,body);
    NSBox *card=managerCard(body);[stack addArrangedSubview:card];managerFill(card,stack);
}
- (void)toggleAdvanced:(id)sender {self.advancedCard.hidden=self.advancedButton.state!=NSControlStateValueOn;}
- (void)buildWindow {
    self.installation=[[NSUserDefaults standardUserDefaults] stringForKey:@"InstallationDirectory"] ?: [managerHome() stringByAppendingPathComponent:@"Library/Application Support/inkscape-mcp"];
    if(![[NSFileManager defaultManager] fileExistsAtPath:[[NSBundle mainBundle].resourcePath stringByAppendingPathComponent:@"offline-runtime.tar.gz"]]){
        NSString *legacyRoot=[[NSBundle mainBundle].bundlePath stringByDeletingLastPathComponent].stringByDeletingLastPathComponent;
        if([[NSFileManager defaultManager] fileExistsAtPath:[legacyRoot stringByAppendingPathComponent:@"FILES.json"]])[[NSUserDefaults standardUserDefaults] setObject:legacyRoot forKey:@"BundledLegacyPackageDirectory"];
    }
    self.buttons=[NSMutableArray new];self.updateButtons=[NSMutableArray new];
    // Boards 45–46 specify 680 × 600 points of content. AppKit adds the title bar.
    self.window=[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,680,600) styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskMiniaturizable|NSWindowStyleMaskResizable backing:NSBackingStoreBuffered defer:NO];
    self.window.title=@"Inkscape MCP Manager";self.window.delegate=self;self.window.contentMinSize=NSMakeSize(620,600);self.window.backgroundColor=NSColor.windowBackgroundColor;
    NSView *content=self.window.contentView;
    NSImageView *icon=[NSImageView imageViewWithImage:NSApp.applicationIconImage];icon.imageScaling=NSImageScaleProportionallyUpOrDown;
    [icon.widthAnchor constraintEqualToConstant:48].active=YES;[icon.heightAnchor constraintEqualToConstant:48].active=YES;
    NSTextField *title=managerLabel(@"Inkscape MCP",24,NSColor.labelColor);title.font=[NSFont systemFontOfSize:24 weight:NSFontWeightSemibold];
    self.summary=managerLabel(@"Connect your SVG workspace to your AI tools.",12,NSColor.secondaryLabelColor);
    NSStackView *header=managerStack(@[icon,managerStack(@[title,self.summary],NSUserInterfaceLayoutOrientationVertical,4)],NSUserInterfaceLayoutOrientationHorizontal,14);
    header.translatesAutoresizingMaskIntoConstraints=NO;[content addSubview:header];
    NSScrollView *scroll=[NSScrollView new];scroll.drawsBackground=NO;scroll.hasVerticalScroller=YES;scroll.autohidesScrollers=YES;scroll.translatesAutoresizingMaskIntoConstraints=NO;[content addSubview:scroll];
    NSView *document=[ManagerDocumentView new];document.translatesAutoresizingMaskIntoConstraints=NO;scroll.documentView=document;
    NSStackView *stack=managerStack(@[],NSUserInterfaceLayoutOrientationVertical,12);stack.translatesAutoresizingMaskIntoConstraints=NO;[document addSubview:stack];
    self.installed=managerLabel(@"Installation has not been verified yet.",11,NSColor.secondaryLabelColor);self.installed.selectable=YES;
    self.available=managerLabel(@"The bundled version is ready to install offline.",12,NSColor.secondaryLabelColor);
    self.status=managerLabel(@"Checking this installation…",12,NSColor.secondaryLabelColor);
    self.status.maximumNumberOfLines=0;self.status.lineBreakMode=NSLineBreakByWordWrapping;self.status.selectable=YES;
    self.installationLabel=[self pathLabel:self.installation];
    self.candidates=[NSPopUpButton new];[self.candidates addItemWithTitle:@"New installation"];
    self.codex=[self button:@"Codex (app + CLI)" action:@selector(changeOptions:)];self.codex.buttonType=NSButtonTypeSwitch;self.codex.state=NSControlStateValueOn;
    self.claude=[self button:@"Claude Code" action:@selector(changeOptions:)];self.claude.buttonType=NSButtonTypeSwitch;
    self.skills=[self button:@"Install agent skill" action:@selector(changeOptions:)];self.skills.buttonType=NSButtonTypeSwitch;self.skills.state=NSControlStateValueOn;
    self.clientHint=managerLabel(@"Codex uses one shared configuration for the desktop app and CLI.",11,NSColor.secondaryLabelColor);
    NSStackView *clients=managerStack(@[managerStack(@[self.codex,self.claude],NSUserInterfaceLayoutOrientationHorizontal,24),self.clientHint,self.skills],NSUserInterfaceLayoutOrientationVertical,10);
    managerFill(self.clientHint,clients);[self addSection:@"Connect your tools" content:clients to:stack];
    self.workspaceLabel=[self pathLabel:@"Choose the folder containing your SVG drawings."];
    [self addSection:@"SVG workspace" content:[self pathRow:self.workspaceLabel button:@"Choose folder…" action:@selector(chooseWorkspace:)] to:stack];
    self.inkscapeLabel=[self pathLabel:@"Looking for Inkscape 1.4 or newer…"];
    [self addSection:@"Inkscape" content:[self pathRow:self.inkscapeLabel button:@"Choose app…" action:@selector(chooseInkscape:)] to:stack];
    self.channel=[NSPopUpButton new];[self.channel addItemsWithTitles:@[@"Stable releases",@"Prereleases"]];
    if([[[NSBundle mainBundle] objectForInfoDictionaryKey:@"InkscapeMCPChannel"] isEqualToString:@"prerelease"])[self.channel selectItemAtIndex:1];
    self.channel.target=self;self.channel.action=@selector(changeOptions:);
    self.previewChannelButton=[self button:@"Use prereleases" action:@selector(usePrereleases:)];self.previewChannelButton.hidden=YES;
    self.channelHint=managerLabel(@"",11,NSColor.secondaryLabelColor);
    NSString *savedChannel=[[NSUserDefaults standardUserDefaults] stringForKey:@"UpdateChannel"] ?: [[NSUserDefaults standardUserDefaults] stringForKey:@"SelectedUpdateChannel"];
    if(savedChannel)[self.channel selectItemAtIndex:[savedChannel isEqualToString:@"stable"] ? 0 : 1];
    self.managerAvailable=managerLabel(@"Manager updates are checked separately.",12,NSColor.secondaryLabelColor);
    self.managerUpdateButton=[self button:@"Review Manager update…" action:@selector(updateManager:)];self.managerUpdateButton.enabled=NO;
    NSStackView *updates=managerStack(@[managerStack(@[self.channel,self.previewChannelButton],NSUserInterfaceLayoutOrientationHorizontal,10),self.channelHint,self.available,self.managerAvailable,self.managerUpdateButton],NSUserInterfaceLayoutOrientationVertical,8);
    managerFill(self.managerAvailable,updates);managerFill(self.channelHint,updates);managerFill(self.available,updates);[self addSection:@"Updates" content:updates to:stack];
    self.advancedButton=[self button:@"Advanced" action:@selector(toggleAdvanced:)];self.advancedButton.bezelStyle=NSBezelStyleDisclosure;self.advancedButton.buttonType=NSButtonTypePushOnPushOff;
    self.advancedButton.accessibilityLabel=@"Advanced settings";
    [stack addArrangedSubview:managerStack(@[self.advancedButton,managerLabel(@"Advanced",12,NSColor.labelColor),managerLabel(@"Installation, versions & recovery",11,NSColor.secondaryLabelColor)],NSUserInterfaceLayoutOrientationHorizontal,8)];
    [self.candidates setContentCompressionResistancePriority:250 forOrientation:NSLayoutConstraintOrientationHorizontal];self.candidates.cell.lineBreakMode=NSLineBreakByTruncatingMiddle;
    NSStackView *found=managerStack(@[self.candidates,[self button:@"Use selection" action:@selector(selectCandidate:)],[self button:@"Choose installation…" action:@selector(choose:)]],NSUserInterfaceLayoutOrientationHorizontal,8);
    NSButton *settings=[self button:@"Software updates…" action:@selector(showSettings:)];[stack addArrangedSubview:settings];
    NSButton *instructions=[self button:@"Instructions only" action:@selector(instructions:)];NSButton *runtime=[self button:@"Runtime only" action:@selector(runtime:)];
    self.rollbackButton=[self button:@"Roll back" action:@selector(rollback:)];[self.updateButtons addObjectsFromArray:@[instructions,runtime]];
    NSStackView *advancedContent=managerStack(@[managerLabel(@"MCP installation",12,NSColor.labelColor),self.installationLabel,found,self.installed,managerStack(@[instructions,runtime,self.rollbackButton],NSUserInterfaceLayoutOrientationHorizontal,8),managerLabel(@"Your drawings and unrelated client settings are preserved. New monitoring is off.",11,NSColor.secondaryLabelColor)],NSUserInterfaceLayoutOrientationVertical,12);
    managerFill(self.installed,advancedContent);managerFill(self.installationLabel,advancedContent);managerFill(found,advancedContent);
    self.advancedCard=managerCard(advancedContent);self.advancedCard.hidden=YES;[stack addArrangedSubview:self.advancedCard];managerFill(self.advancedCard,stack);
    self.statusTitle=managerLabel(@"Checking installation",12,NSColor.labelColor);self.statusTitle.font=[NSFont systemFontOfSize:12 weight:NSFontWeightSemibold];
    self.statusIcon=[NSImageView new];[self.statusIcon.widthAnchor constraintEqualToConstant:18].active=YES;[self.statusIcon.heightAnchor constraintEqualToConstant:18].active=YES;
    self.progress=[NSProgressIndicator new];self.progress.style=NSProgressIndicatorStyleSpinning;self.progress.controlSize=NSControlSizeSmall;self.progress.indeterminate=YES;[self.progress.widthAnchor constraintEqualToConstant:16].active=YES;
    NSStackView *statusText=managerStack(@[self.statusTitle,self.status],NSUserInterfaceLayoutOrientationVertical,4);managerFill(self.status,statusText);
    NSStackView *statusRow=managerStack(@[self.statusIcon,statusText,self.progress],NSUserInterfaceLayoutOrientationHorizontal,10);
    NSBox *statusCard=managerCard(statusRow);statusCard.translatesAutoresizingMaskIntoConstraints=NO;[content addSubview:statusCard];
    self.installButton=[self button:@"Review installation" action:@selector(install:)];self.installButton.keyEquivalent=@"\r";
    self.checkButton=[self button:@"Check updates" action:@selector(check:)];self.cancelButton=[self button:@"Cancel review" action:@selector(cancelPrepared:)];self.recoverButton=[self button:@"Recover / retry" action:@selector(recover:)];
    NSStackView *actions=managerStack(@[self.recoverButton,self.cancelButton,managerSpacer(),self.checkButton,self.installButton],NSUserInterfaceLayoutOrientationHorizontal,10);actions.translatesAutoresizingMaskIntoConstraints=NO;[content addSubview:actions];
    [NSLayoutConstraint activateConstraints:@[
        [header.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:24],[header.topAnchor constraintEqualToAnchor:content.topAnchor constant:22],[header.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-24],
        [scroll.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:24],[scroll.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-24],[scroll.topAnchor constraintEqualToAnchor:header.bottomAnchor constant:22],[scroll.bottomAnchor constraintEqualToAnchor:statusCard.topAnchor constant:-16],
        [document.widthAnchor constraintEqualToAnchor:scroll.contentView.widthAnchor],[stack.leadingAnchor constraintEqualToAnchor:document.leadingAnchor],[stack.trailingAnchor constraintEqualToAnchor:document.trailingAnchor],[stack.topAnchor constraintEqualToAnchor:document.topAnchor],[stack.bottomAnchor constraintEqualToAnchor:document.bottomAnchor],
        [statusCard.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:24],[statusCard.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-24],[statusCard.bottomAnchor constraintEqualToAnchor:actions.topAnchor constant:-14],
        [actions.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:24],[actions.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-24],[actions.bottomAnchor constraintEqualToAnchor:content.bottomAnchor constant:-20]
    ]];
self.connectionScroll=scroll;self.connectionStatus=statusCard;self.connectionActions=actions;
self.managerPanel=[NSView new];self.managerPanel.translatesAutoresizingMaskIntoConstraints=NO;self.managerPanel.hidden=YES;[content addSubview:self.managerPanel];
[NSLayoutConstraint activateConstraints:@[[self.managerPanel.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:28],[self.managerPanel.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-28],[self.managerPanel.topAnchor constraintEqualToAnchor:header.bottomAnchor constant:34],[self.managerPanel.bottomAnchor constraintEqualToAnchor:content.bottomAnchor constant:-28]]];
[self setPhase:@"loading" message:@"Checking installed files and client settings…"];

}
- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    self.launchBundleID=[self removableBundleIdentity];
    [self buildWindow];[self.window center];[self.window makeKeyAndOrderFront:nil];[NSApp activateIgnoringOtherApps:YES];[self run:@[@"manager-prepare"] request:nil];
}
- (BOOL)windowShouldClose:(NSWindow *)sender {
    if(self.running){self.status.stringValue=@"Wait for the current operation to finish before closing.";return NO;}
    if(self.managerReview){
        if(!self.detailsWindow){self.quitAfterDiscard=YES;[self cancelManagerReview:nil];}
        return NO;
    }
    return YES;
}
- (BOOL)applicationShouldTerminateAfterLastWindowClosed:(NSApplication *)sender {return YES;}
- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)sender {
    return [self windowShouldClose:self.window] ? NSTerminateNow : NSTerminateCancel;
}
- (void)inspect {
    [self bindManagerContext];self.inspected=NO;
    [self setPhase:@"loading" message:@"Checking installed files and client settings…"];
    [self run:self.legacySource ? @[@"install-inspect",@"--source",self.legacySource] : @[@"install-inspect"] request:nil];
}
- (void)cancelPrepared:(id)sender {if(self.running)return;self.preparation=nil;self.cancelButton.enabled=NO;[self inspect];}
- (void)changeOptions:(id)sender {
    BOOL hadUpdate=self.updateAvailable;
    [self invalidateCheck];
    self.preparation=nil;
    if(sender!=self.channel){
        self.configurationChanged=YES;
        if(self.hasInstallation && hadUpdate)self.available.stringValue=@"An update is available. Save your changes before updating.";
    }
    if(sender==self.channel){[[NSUserDefaults standardUserDefaults] setObject:self.channel.indexOfSelectedItem==0 ? @"stable" : @"prerelease" forKey:@"SelectedUpdateChannel"];self.updateAvailable=NO;self.available.stringValue=self.hasInstallation ? @"Check for updates on the selected channel." : @"The bundled version is ready to install offline.";}
    if(self.repairRequired)[self setPhase:@"damaged" message:self.inkscape ? @"Review the repair. Your versions and connection settings will be kept." : @"Choose Inkscape again to review a repair."];
    else if(!self.recoveryRequired)[self setPhase:@"ready" message:self.codex.state!=NSControlStateValueOn && self.claude.state!=NSControlStateValueOn ? @"Select at least one client to continue." : !self.workspace ? @"Choose an SVG workspace to continue. Installation works offline." : !self.inkscape ? @"Choose Inkscape to continue." : self.configuring ? @"Review connection changes. The installed runtime and instructions will be kept." : @"Review your choices to verify the MCP connection before installing."];
    else [self refreshControls];
    if(sender==self.channel)[self startUpdateCheck];
}
- (void)choose:(id)sender {
    NSOpenPanel *panel=[NSOpenPanel openPanel];panel.canChooseDirectories=YES;panel.canChooseFiles=NO;panel.allowsMultipleSelection=NO;panel.message=@"Advanced recovery: choose a permanent installation or legacy source folder.";
    if([panel runModal]==NSModalResponseOK){[self selectPath:panel.URL.path];}
}
- (void)selectPath:(NSString *)path {
    [self invalidateCheck];self.completionMessage=nil;self.inspected=NO;
    self.hasInstallation=NO;self.installedComponents=nil;self.updateHistory=nil;self.rollbackAvailable=NO;
    self.componentsExpanded=NO;self.repairKind=nil;self.inspectingRepair=NO;self.removalRecoveryRequired=NO;
    self.clientDiscovery=nil;self.recoveryRequired=NO;self.repairRequired=NO;self.managerRecoveryRequired=NO;
    self.installed.stringValue=@"Installation has not been verified yet.";
    self.available.stringValue=@"Check the selected installation first.";
    self.managerAvailable.stringValue=@"";self.summary.stringValue=@"Checking installation…";
    if([[NSFileManager defaultManager] fileExistsAtPath:[path stringByAppendingPathComponent:@".inkscape-mcp-local/setup.conf"]]){self.legacySource=path;self.installButton.title=@"Upgrade existing installation";[self run:@[@"install-inspect",@"--source",path] request:nil];}
    else {self.legacySource=nil;self.installation=path;[[NSUserDefaults standardUserDefaults] setObject:path forKey:@"InstallationDirectory"];[self inspect];}
    [self setPath:self.installation label:self.installationLabel];
    self.preparation=nil;
}
- (void)selectCandidate:(id)sender {
    NSString *path=self.candidates.selectedItem.representedObject;
    if(path)[self selectPath:path];
    else [self selectPath:[managerHome() stringByAppendingPathComponent:@"Library/Application Support/inkscape-mcp"]];
}
- (void)chooseWorkspace:(id)sender {
    NSOpenPanel *panel=[NSOpenPanel openPanel];panel.canChooseDirectories=YES;panel.canChooseFiles=NO;panel.allowsMultipleSelection=NO;panel.message=@"Choose the existing folder for your SVG drawings.";
    if([panel runModal]==NSModalResponseOK){self.workspace=panel.URL.path;[self setPath:self.workspace label:self.workspaceLabel];[self changeOptions:sender];}
}
- (void)chooseInkscape:(id)sender {
    NSOpenPanel *panel=[NSOpenPanel openPanel];panel.canChooseDirectories=NO;panel.canChooseFiles=YES;panel.allowsMultipleSelection=NO;panel.message=@"Choose Inkscape.app, or its inkscape executable.";
    if([panel runModal]==NSModalResponseOK){NSString *path=panel.URL.path;if([path.pathExtension isEqualToString:@"app"])path=[path stringByAppendingPathComponent:@"Contents/MacOS/inkscape"];self.inkscape=path;[self setPath:path label:self.inkscapeLabel];[self changeOptions:sender];}
}
- (NSString *)packageRoot {
    return [[NSUserDefaults standardUserDefaults] stringForKey:@"BundledLegacyPackageDirectory"] ?: [[NSBundle mainBundle].bundlePath stringByDeletingLastPathComponent].stringByDeletingLastPathComponent;
}
- (void)install:(id)sender {
    if(self.running || self.recoveryRequired || !self.inspected || [self.repairKind isEqual:@"unavailable"])return;
    if(self.reviewingUpdate){[self both:sender];return;}
    if(self.preparation){[self run:@[@"install-activate",@"--preparation",self.preparation] request:nil];return;}
    if(!self.workspace || !self.inkscape){[self setPhase:@"failed" message:@"Choose an SVG workspace and Inkscape before installing."];return;}
    NSMutableArray *clients=[NSMutableArray new];if(self.codex.state==NSControlStateValueOn)[clients addObject:@"codex"];if(self.claude.state==NSControlStateValueOn)[clients addObject:@"claude"];
    if(!self.repairRequired && !clients.count){[self setPhase:@"failed" message:@"Choose Codex, Claude Code, or both."];return;}
    NSString *resources=[NSBundle mainBundle].resourcePath;
    NSString *package=[resources stringByAppendingPathComponent:@"offline-runtime.tar.gz"];
    if(![[NSFileManager defaultManager] fileExistsAtPath:package])package=[self packageRoot];
    NSMutableDictionary *request=[@{@"package":package,@"instructions":[resources stringByAppendingPathComponent:@"instructions"],@"workspace":self.workspace,@"inkscape":self.inkscape,@"clients":clients,@"install_skills":(self.skills.state==NSControlStateValueOn ? @YES : @NO),@"channel":self.channel.indexOfSelectedItem==0 ? @"stable" : @"prerelease"} mutableCopy];
    request[@"expect_installed"]=@(self.hasInstallation);
    if(self.configuring)request[@"configure_only"]=@YES;
    if(self.hasInstallation){
        NSMutableArray *connected=[NSMutableArray new];
        for(NSDictionary *client in self.clientDiscovery){
            if([client[@"binding"][@"status"] isEqual:@"selected"] && [clients containsObject:client[@"name"]])[connected addObject:client[@"name"]];
        }
        request[@"expected_connected"]=connected;
    }
    if(self.hasInstallation || self.legacySource){
        request[@"workspace_changed"]=@(![self.workspace isEqual:self.savedWorkspace]);
        request[@"inkscape_changed"]=@(![self.inkscape isEqual:self.savedInkscape]);
    }
    if(self.legacySource)request[@"legacy_source"]=self.legacySource;
    if(self.repairRequired){
        request[@"repair_only"]=@YES;request[@"clients"]=@[];request[@"expected_connected"]=@[];
        request[@"install_skills"]=@NO;request[@"workspace_changed"]=@NO;
        request[@"workspace"]=self.savedWorkspace ?: self.workspace;
    }
    [self run:@[@"install-prepare"] request:request];
}
- (void)check:(id)sender {[self startUpdateCheck];}
- (void)instructions:(id)sender {[self update:@[@"--instructions"]];}
- (void)runtime:(id)sender {[self update:@[@"--runtime"]];}
- (void)both:(id)sender {[self update:@[]];}
- (BOOL)confirmRollback {
    NSAlert *alert=[NSAlert new];alert.messageText=@"Restore the previous connection?";
    alert.informativeText=@"This can restore earlier versions, client settings and managed skills. Manager and your drawings will stay unchanged.";
    [alert addButtonWithTitle:@"Cancel"];[alert addButtonWithTitle:@"Roll back"];
    return [alert runModal]==NSAlertSecondButtonReturn;
}
- (void)rollback:(id)sender {
    if(!self.rollbackButton.enabled || self.running || !self.inspected || self.preparation || self.recoveryRequired || self.repairRequired || !self.rollbackAvailable)return;
    NSUInteger generation=self.generation;
    if(![self confirmRollback] || self.generation!=generation)return;
    [self backToConnection:sender];[self run:@[@"rollback"] request:nil];
}
- (void)recover:(id)sender {
    self.managerFailureBeforeActivation=NO;
    if(self.removalRecoveryRequired){
        if(self.running || self.legacySource || self.preparation || self.managerReview)return;
        self.removalIncludesApp=NO;
        [self run:@[@"uninstall"] request:nil];
    }else if([[NSFileManager defaultManager] fileExistsAtPath:self.installation])[self run:@[@"install-recover"] request:nil];
    else [self inspect];
}
- (void)update:(NSArray *)options {NSMutableArray *args=[NSMutableArray arrayWithObjects:@"update",@"--check",nil];[args addObjectsFromArray:options];[args addObjectsFromArray:@[@"--channel",self.channel.indexOfSelectedItem==0 ? @"stable" : @"prerelease"]];[self run:args request:nil];}
- (void)invalidateCheck {
    self.managerOffer=nil;self.managerReview=nil;self.updateAvailable=NO;
    self.componentCheck=nil;self.managerCheckResult=nil;
    self.componentCheckError=nil;self.managerCheckError=nil;self.lastUpdateCheck=nil;
    NSTask *managerTask=self.managerCheckTask;self.managerCheckTask=nil;
    if(managerTask.running){[managerTask terminate];dispatch_after(dispatch_time(DISPATCH_TIME_NOW,2*NSEC_PER_SEC),dispatch_get_main_queue(),^{if(managerTask.running)kill(managerTask.processIdentifier,SIGKILL);});}
    self.generation++;NSTask *task=self.checkTask;self.checkTask=nil;
    if(task.running){[task terminate];dispatch_after(dispatch_time(DISPATCH_TIME_NOW,2*NSEC_PER_SEC),dispatch_get_main_queue(),^{if(task.running)kill(task.processIdentifier,SIGKILL);});}
}
- (BOOL)acceptsCheck:(NSUInteger)generation installation:(NSString *)installation channel:(NSInteger)channel {
    return generation==self.generation && [installation isEqualToString:self.installation] && channel==self.channel.indexOfSelectedItem && !self.running && !self.preparation && !self.managerReview && !self.recoveryRequired;
}
- (BOOL)completeComponentCheck:(NSDictionary *)result {
    id plan=result[@"plan"];
    if(![plan isKindOfClass:NSDictionary.class])return NO;
    BOOL changed=NO;
    for(NSString *component in @[@"runtime",@"instructions"]){
        id row=plan[component];
        if(![row isKindOfClass:NSDictionary.class] || ![row[@"changes"] isKindOfClass:NSNumber.class])return NO;
        changed=changed || [row[@"changes"] boolValue];
    }
    return [result[@"update_available"] isEqual:@(changed)] &&
        (!changed || [result[@"available"] isKindOfClass:NSDictionary.class]);
}
- (void)applyCheck:(NSDictionary *)result error:(NSString *)error generation:(NSUInteger)generation installation:(NSString *)installation channel:(NSInteger)channel {
    if(![self acceptsCheck:generation installation:installation channel:channel])return;
    if(!error && ![self completeComponentCheck:result])error=@"Incomplete update check.";
    self.componentCheck=error ? nil : result;self.componentCheckError=error;self.lastUpdateCheck=[NSDate date];
    self.updateAvailable=!error && [result[@"update_available"] boolValue];
    if(error)self.available.stringValue=[NSString stringWithFormat:@"Update check unavailable. %@ Local setup remains available.",error];
    else if(self.updateAvailable){
        NSString *action=!self.hasInstallation ? @"Install the bundled version, then review this update." : self.repairRequired ? @"Repair the launcher before updating." : self.configurationChanged ? @"Save your changes before updating." : @"Choose Review update to see the component plan.";
        self.available.stringValue=[NSString stringWithFormat:@"Available from %@. %@",result[@"available"][@"distribution"],action];
    }else if(self.manualConnection){
        self.available.stringValue=@"Local builds are updated manually.";
    }else {
        NSDictionary *plan=result[@"plan"];
        self.available.stringValue=[NSString stringWithFormat:@"Runtime — %@\nInstructions — %@",plan[@"runtime"][@"reason"],plan[@"instructions"][@"reason"]];
    }
    self.previewChannelButton.hidden=!(error && channel==0 && [error isEqualToString:@"no compatible update release found on the selected channel"]);
    [self refreshControls];[self refreshUpdatePages];
}
- (void)startUpdateCheck {
    if(self.checkTask || self.managerCheckTask || self.running || self.preparation || self.managerReview)return;
    self.componentCheck=nil;self.managerCheckResult=nil;self.componentCheckError=nil;self.managerCheckError=nil;
    self.updateAvailable=NO;self.managerOffer=nil;
    [self refreshControls];[self startManagerCheck];
    if(self.recoveryRequired)return;
    NSString *executable=[[NSBundle mainBundle].bundlePath stringByAppendingPathComponent:@"Contents/Helpers/inkscape-mcp-launcher"];
    NSTask *task=[NSTask new];task.executableURL=[NSURL fileURLWithPath:executable];
    NSUInteger generation=self.generation;NSString *installation=[self.installation copy];NSInteger channel=self.channel.indexOfSelectedItem;
    task.arguments=@[@"manager-check",@"--source",[NSBundle mainBundle].resourcePath,@"--install-dir",installation,@"--channel",channel==0 ? @"stable" : @"prerelease",@"--json"];
    NSPipe *output=[NSPipe pipe];task.standardOutput=output;task.standardError=[NSFileHandle fileHandleWithNullDevice];task.standardInput=[NSFileHandle fileHandleWithNullDevice];
    NSError *error=nil;if(![task launchAndReturnError:&error]){[self applyCheck:nil error:@"Unable to start the bundled update checker." generation:generation installation:installation channel:channel];return;}
    self.checkTask=task;self.available.stringValue=@"Checking GitHub for compatible updates…";[self refreshUpdatePages];
    __block BOOL timedOut=NO;NSTimeInterval deadline=NSProcessInfo.processInfo.systemUptime+22;
    managerTaskDeadline(task,20,2,^BOOL{return self.checkTask==task;},^{timedOut=YES;});
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY,0),^{
        NSData *out=managerReadOutput(output.fileHandleForReading,task,deadline,nil);[task waitUntilExit];
        dispatch_async(dispatch_get_main_queue(),^{
            if(self.checkTask!=task)return;self.checkTask=nil;
            NSDictionary *result=out.length ? [NSJSONSerialization JSONObjectWithData:out options:0 error:nil] : nil;
            if(![result isKindOfClass:NSDictionary.class])result=nil;
            NSString *failure=timedOut ? @"The request timed out." : task.terminationStatus!=0 || !result ? result[@"error"] ?: @"GitHub could not be reached." : nil;
            [self applyCheck:result error:failure generation:generation installation:installation channel:channel];
        });
    });
}
- (BOOL)acceptsManagerCheck:(NSUInteger)generation installation:(NSString *)installation channel:(NSInteger)channel {
    return generation==self.generation && [installation isEqual:self.installation] && channel==self.channel.indexOfSelectedItem && !self.running && !self.preparation && !self.managerReview;
}
- (void)applyManagerCheck:(NSDictionary *)result error:(NSString *)error generation:(NSUInteger)generation installation:(NSString *)installation channel:(NSInteger)channel {
    if(![self acceptsManagerCheck:generation installation:installation channel:channel])return;
    if(!error && (![result[@"manager_update_available"] isKindOfClass:NSNumber.class] ||
       ([result[@"manager_update_available"] boolValue] && ![result[@"manager_available"] isKindOfClass:NSDictionary.class])))error=@"Incomplete Manager check.";
    self.managerCheckResult=error ? nil : result;self.managerCheckError=error;self.lastUpdateCheck=[NSDate date];
    self.managerOffer=!error && [result[@"manager_update_available"] boolValue] ? result[@"manager_available"] : nil;
    if(error)self.managerAvailable.stringValue=[NSString stringWithFormat:@"Manager check unavailable: %@ Local setup remains available.",error];
    else if(self.managerOffer)self.managerAvailable.stringValue=[NSString stringWithFormat:@"Manager %@ is available. Review the verified download before restarting.",self.managerOffer[@"tag"]];
    else if(self.localManager)self.managerAvailable.stringValue=@"This build of Manager is updated manually.";
    else if(self.unknownManagerVersion)self.managerAvailable.stringValue=@"Manager could not compare this version with a release.";
    else self.managerAvailable.stringValue=@"No newer Manager on this channel.";
    [self refreshControls];
    [self refreshUpdatePages];
}
- (void)startManagerCheck {
    if(self.managerCheckTask || self.running || self.preparation || self.managerReview)return;
    NSTask *task=[NSTask new];task.executableURL=[NSURL fileURLWithPath:[[NSBundle mainBundle].bundlePath stringByAppendingPathComponent:@"Contents/Helpers/inkscape-mcp-launcher"]];
    NSUInteger generation=self.generation;NSString *installation=[self.installation copy];NSInteger channel=self.channel.indexOfSelectedItem;
    task.arguments=@[@"manager-online-check",@"--install-dir",installation,@"--channel",channel==0 ? @"stable" : @"prerelease",@"--json"];
    NSPipe *output=[NSPipe pipe];task.standardOutput=output;task.standardError=[NSFileHandle fileHandleWithNullDevice];task.standardInput=[NSFileHandle fileHandleWithNullDevice];
    NSError *error=nil;if(![task launchAndReturnError:&error]){[self applyManagerCheck:nil error:@"Unable to start Manager checker." generation:generation installation:installation channel:channel];return;}
    self.managerCheckTask=task;self.managerAvailable.stringValue=@"Checking GitHub for Manager updates…";[self refreshUpdatePages];
    __block BOOL timedOut=NO;NSTimeInterval deadline=NSProcessInfo.processInfo.systemUptime+22;
    managerTaskDeadline(task,20,2,^BOOL{return self.managerCheckTask==task;},^{timedOut=YES;});
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY,0),^{
        NSData *out=managerReadOutput(output.fileHandleForReading,task,deadline,nil);[task waitUntilExit];
        dispatch_async(dispatch_get_main_queue(),^{
            if(self.managerCheckTask!=task)return;self.managerCheckTask=nil;
            NSDictionary *result=out.length ? [NSJSONSerialization JSONObjectWithData:out options:0 error:nil] : nil;if(![result isKindOfClass:NSDictionary.class])result=nil;
            [self applyManagerCheck:result error:timedOut ? @"The request timed out." : task.terminationStatus!=0 || !result ? result[@"error"] ?: @"GitHub could not be reached." : nil generation:generation installation:installation channel:channel];
        });
    });
}
- (void)updateManager:(id)sender {
    if(!self.managerOffer || self.running || self.preparation || self.managerReview || self.recoveryRequired)return;
    self.reviewOffer=self.managerOffer;self.managerFailure=nil;self.managerFailureBeforeActivation=YES;[self showManagerPage:@"preparing"];
    [self run:@[@"manager-online-prepare",@"--channel",self.channel.indexOfSelectedItem==0 ? @"stable" : @"prerelease"] request:nil];
}
- (void)usePrereleases:(id)sender {[self.channel selectItemAtIndex:1];self.previewChannelButton.hidden=YES;[self changeOptions:self.channel];[self setPhase:self.state message:@"Prereleases selected. Choose Check updates to review availability, then Update now to install."];}
- (void)beginManagerActivation:(NSDictionary *)result {
    NSTask *task=[NSTask new];task.executableURL=[NSURL fileURLWithPath:result[@"activation_helper"]];
    task.arguments=@[@"manager-online-activate",@"--preparation",result[@"review_id"],@"--parent-pid",[NSString stringWithFormat:@"%d",getpid()],@"--install-dir",self.installation,@"--json"];
    NSPipe *output=[NSPipe pipe];task.standardInput=[NSFileHandle fileHandleWithNullDevice];task.standardOutput=output;task.standardError=[NSFileHandle fileHandleWithNullDevice];
    NSError *error=nil;if(![task launchAndReturnError:&error]){
        self.discardFailure=error.localizedDescription;
        [self discardManagerPreparation:result online:YES];return;
    }
    self.running=task;[self showManagerPage:@"handoff"];[self setPhase:@"busy" message:@"Verifying the reviewed Manager update before restart…"];
    managerTaskDeadline(task,20,2,^BOOL{return self.running==task;},^{});
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        NSData *out=managerReadOutput(output.fileHandleForReading,task,NSProcessInfo.processInfo.systemUptime+22,^(NSData *line){
            NSDictionary *event=[NSJSONSerialization JSONObjectWithData:line options:0 error:nil];
            if(![event isKindOfClass:NSDictionary.class] || ![event[@"manager_activation_ready"] boolValue] || ![event[@"review_id"] isEqual:result[@"review_id"]])return;
            dispatch_async(dispatch_get_main_queue(),^{if(self.running!=task)return;self.running=nil;[self invalidateCheck];[[NSUserDefaults standardUserDefaults] synchronize];[NSApp terminate:nil];});
        });
        [task waitUntilExit];dispatch_async(dispatch_get_main_queue(),^{if(self.running!=task)return;self.running=nil;
            NSDictionary *failure=out.length ? [NSJSONSerialization JSONObjectWithData:out options:0 error:nil] : nil;
            [self failManagerUpdate:[failure isKindOfClass:NSDictionary.class] ? failure[@"error"] ?: @"Manager activation did not reach a safe restart point; retry review." : @"Manager activation did not reach a safe restart point; retry review."];
        });
    });
}
- (BOOL)matchesInstallationRequest:(NSDictionary *)result {
    NSString *token=result[@"preparation_id"];
    return [token isKindOfClass:NSString.class] && [[NSUUID alloc] initWithUUIDString:token] &&
        [result[@"state"] isEqual:@"prepared"] && [result[@"configure_only"] isEqual:@(self.configuring)] &&
        [(result[@"repair_only"] ?: @NO) isEqual:@(self.repairRequired)];
}
- (NSString *)installationReview:(NSDictionary *)result {
    NSDictionary *next=result[@"installed"];
    NSMutableString *review=[NSMutableString stringWithString:@"The MCP connection passed."];
    if([result[@"repair_only"] boolValue]){
        [review appendString:@" Repair the connection without changing your versions, workspace, clients or skills."];
    }else if([result[@"configure_only"] boolValue]){
        [review appendFormat:@" Keep runtime %@ and instructions %@.",next[@"runtime_build"],next[@"instructions_version"]];
        if(![result[@"changes"] count])[review appendString:@" No settings will change."];
    }else if(self.repairRequired || self.hasInstallation){
        [review appendFormat:@" Repair from the bundled package in %@? This can install older versions.\nRuntime %@ → %@\nInstructions %@ → %@",self.installation,self.installedComponents[@"runtime_build"] ?: @"unverified",next[@"runtime_build"],self.installedComponents[@"instructions_version"] ?: @"unverified",next[@"instructions_version"]];
    }else [review appendFormat:@" Install into %@?",self.installation];
    if([result[@"workspace_changed"] boolValue])[review appendFormat:@"\nFirst workspace → %@",self.workspace];
    if([result[@"inkscape_changed"] boolValue])[review appendFormat:@"\nInkscape → %@",self.inkscape];
    for(NSDictionary *action in result[@"recovery_actions"])[review appendFormat:@"\n%@\nConfiguration: %@\nSkill: %@\nPrivate backup: %@",action[@"action"],action[@"config"],action[@"skill"],result[@"backup"]];
    if([result[@"skipped_skills"] count])[review appendString:@" User-owned skills will be left untouched."];
    return review;
}
- (NSString *)componentReview:(NSDictionary *)plan {
    NSDictionary *runtime=plan[@"runtime"], *text=plan[@"instructions"];
    NSString *from=text[@"from"], *to=text[@"to"];
    if([text[@"changes"] boolValue] && [from isEqual:to]){
        from=text[@"from_content"];to=text[@"to_content"];
    }
    return [NSString stringWithFormat:@"Runtime %@ → %@ (%@)\nInstructions %@ → %@ (%@)",runtime[@"from"],runtime[@"to"],runtime[@"reason"],from,to,text[@"reason"]];
}
- (BOOL)confirmDiscardAtStartup:(BOOL)installed {
    NSAlert *alert=[NSAlert new];alert.messageText=@"An earlier Manager update is waiting";
    alert.informativeText=installed ? @"Discard its temporary copy to check for a newer version. Your installed version will stay in place." :
        @"Discard the previous temporary copy to review this installation. Nothing will be installed until you confirm.";
    [alert addButtonWithTitle:installed ? @"Keep for later" : @"Cancel"];
    [alert addButtonWithTitle:@"Discard pending update"];
    return [alert runModal]==NSAlertSecondButtonReturn;
}
- (BOOL)handlePendingUpdate:(NSDictionary *)result {
    NSDictionary *pending=result[@"pending_manager_update"];
    if(!pending)return NO;
    if(![pending isKindOfClass:NSDictionary.class] || ![pending[@"preparation_id"] isKindOfClass:NSString.class] ||
       ![[NSUUID alloc] initWithUUIDString:pending[@"preparation_id"]] ||
       ![pending[@"online"] isKindOfClass:NSNumber.class] || ![result[@"manager_ready"] isKindOfClass:NSNumber.class]){
        [self failManagerUpdate:@"Manager couldn’t verify the pending update. No files were changed."];return YES;
    }
    BOOL installed=[result[@"manager_ready"] boolValue];
    if([self confirmDiscardAtStartup:installed]){
        self.discardingAtStartup=YES;self.retryRelocation=!installed;
        [self discardManagerPreparation:pending online:[pending[@"online"] boolValue]];
    }else if(installed)[self inspect];
    else [NSApp terminate:nil];
    return YES;
}
- (void)run:(NSArray *)arguments request:(NSDictionary *)request {
    if(self.running)return;
    BOOL uninstall=[arguments.firstObject isEqual:@"uninstall"];
    // A failed activation also consumes the review. Never retry a stale plan.
    if([arguments containsObject:@"install-activate"])self.preparation=nil;
    BOOL managerOperation=[arguments containsObject:@"manager-online-prepare"] || self.managerPage!=nil || self.startupFailure!=nil;
    [self invalidateCheck];
    NSString *executable=[[NSBundle mainBundle].bundlePath stringByAppendingPathComponent:@"Contents/Helpers/inkscape-mcp-launcher"];
    if(![[NSFileManager defaultManager] isExecutableFileAtPath:executable]){[self helperLaunchFailed:@"The bundled installer is missing or damaged. Download a complete Manager distribution and retry." manager:managerOperation removal:uninstall];return;}
    NSTask *task=[NSTask new];task.executableURL=[NSURL fileURLWithPath:executable];NSMutableArray *args=[arguments mutableCopy];[args addObjectsFromArray:@[@"--install-dir",self.installation,@"--json"]];task.arguments=args;
    NSPipe *input=request ? [NSPipe pipe] : nil;task.standardInput=input ?: [NSFileHandle fileHandleWithNullDevice];NSPipe *output=[NSPipe pipe];NSPipe *errors=[NSPipe pipe];task.standardOutput=output;task.standardError=errors;
    NSError *error=nil;if(![task launchAndReturnError:&error]){[self helperLaunchFailed:error.localizedDescription manager:managerOperation removal:uninstall];return;}
    self.running=task;[self.progress startAnimation:nil];[self setPhase:@"busy" message:[arguments containsObject:@"install-prepare"] ? @"Checking prerequisites, preparing files and checking the MCP connection…" : @"Verifying and applying the selected operation…"];
    dispatch_group_t group=dispatch_group_create();__block NSData *out=nil;__block NSData *err=nil;
    __block BOOL timedOut=NO;
    NSTimeInterval deadline=NSProcessInfo.processInfo.systemUptime+602;
    managerTaskDeadline(task,600,2,^BOOL{return self.running==task;},^{timedOut=YES;});
    if(request){NSData *data=[NSJSONSerialization dataWithJSONObject:request options:0 error:nil];dispatch_group_async(group,dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{managerWriteInput(input.fileHandleForWriting,data,deadline);});}
    dispatch_group_async(group,dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{out=managerReadOutput(output.fileHandleForReading,task,deadline,nil);});
    dispatch_group_async(group,dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{err=managerReadOutput(errors.fileHandleForReading,task,deadline,^(NSData *line){
        NSDictionary *event=[NSJSONSerialization JSONObjectWithData:line options:0 error:nil];
        if(![event isKindOfClass:NSDictionary.class] || ![event[@"event"] isEqualToString:@"progress"])return;
        dispatch_async(dispatch_get_main_queue(),^{if(self.running!=task)return;
            if([event[@"stage"] isEqualToString:@"download"] && [event[@"received_bytes"] isKindOfClass:NSNumber.class]){
                self.status.stringValue=[event[@"total_bytes"] isKindOfClass:NSNumber.class] ? [NSString stringWithFormat:@"Downloaded %@ of %@ bytes…",event[@"received_bytes"],event[@"total_bytes"]] : [NSString stringWithFormat:@"Downloaded %@ bytes…",event[@"received_bytes"]];
            }else if([@[@"prerequisites",@"prepare",@"probe",@"activate",@"complete"] containsObject:event[@"stage"]] && [event[@"message"] isKindOfClass:NSString.class])self.status.stringValue=event[@"message"];
            if(self.pageProgress)self.pageProgress.stringValue=self.status.stringValue;
        });
    });});
    dispatch_group_async(group,dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{[task waitUntilExit];});
    dispatch_group_notify(group,dispatch_get_main_queue(),^{
        self.running=nil;[self.progress stopAnimation:nil];[self refreshControls];
        if(uninstall){
            NSDictionary *removal=managerResponse(out);
            if(timedOut || task.terminationStatus || !removal){
                [self removalFailed:timedOut ? @"The operation timed out. Inspect the installation before trying again." :
                    removal[@"error"] ?: @"Couldn’t verify removal. Check the installation before trying again."];
            }else [self finishRemovalStep:removal arguments:arguments];
            return;
        }
        if([arguments.firstObject isEqual:@"manager-cancel"] || [arguments.firstObject isEqual:@"manager-online-cancel"]){
            NSDictionary *discard=managerResponse(out);
            BOOL ok=!timedOut && !task.terminationStatus && [discard[@"manager_cancelled"] isEqual:@YES] &&
                [discard[@"preparation_id"] isEqual:arguments.lastObject];
            BOOL quit=self.quitAfterDiscard;self.quitAfterDiscard=NO;
            BOOL inspectAfter=self.discardingAtStartup;self.discardingAtStartup=NO;
            BOOL relocateAgain=self.retryRelocation;self.retryRelocation=NO;
            NSString *failure=self.discardFailure;self.discardFailure=nil;
            if(!ok){
                self.reviewOffer=nil;
                [self failManagerUpdate:@"Installation was cancelled. Manager couldn’t safely remove the temporary copy."];
            }else if(failure)[self failManagerUpdate:failure];
            else if(quit)[NSApp terminate:nil];
            else if(relocateAgain)[self run:@[@"manager-prepare"] request:nil];
            else if(inspectAfter)[self inspect];
            else if([arguments.firstObject isEqual:@"manager-online-cancel"])[self finishCancelledReview];
            else [NSApp terminate:nil];
            return;
        }

        if(timedOut && [arguments containsObject:@"manager-prepare"]){[self startupManagerFailed:@"Manager startup verification timed out."];return;}
        if(timedOut && [arguments containsObject:@"install-inspect"] && self.startupFailure){[self startupInspectionFailed:@"The installation inspection timed out."];return;}
        if(timedOut && managerOperation){[self failManagerUpdate:@"The operation timed out. Return to settings to inspect recovery before trying again."];return;}
        if(timedOut){self.preparation=nil;self.cancelButton.enabled=NO;[self setPhase:@"failed" message:@"The operation timed out. Use Recover / retry before trying again."];return;}
        NSDictionary *result=managerResponse(out);
        if([arguments containsObject:@"manager-prepare"] && (![result isKindOfClass:NSDictionary.class] || task.terminationStatus!=0)){[self startupManagerFailed:result[@"error"] ?: @"Manager startup verification was interrupted."];return;}
        if([arguments containsObject:@"install-inspect"] && self.startupFailure && (![result isKindOfClass:NSDictionary.class] || task.terminationStatus!=0)){[self startupInspectionFailed:result[@"error"] ?: @"No valid response."];return;}
        if(managerOperation && (![result isKindOfClass:NSDictionary.class] || task.terminationStatus!=0)){[self failManagerUpdate:result[@"error"] ?: @"Manager preparation was interrupted. Return to settings and review again."];return;}
        if(![result isKindOfClass:NSDictionary.class]){[self setPhase:@"failed" message:err.length ? [[NSString alloc] initWithData:err encoding:NSUTF8StringEncoding] : @"Operation interrupted. Use Recover / retry before trying again."];return;}
        self.previewChannelButton.hidden=YES;
        if(task.terminationStatus!=0){
            if([arguments containsObject:@"update"] && self.channel.indexOfSelectedItem==0 && [result[@"error"] isEqualToString:@"no compatible update release found on the selected channel"]){self.previewChannelButton.hidden=NO;[self setPhase:@"installed" message:@"Stable releases currently have no eligible updates. Stay on Stable, or choose Use prereleases to check preview versions."];return;}
            [self setPhase:@"failed" message:result[@"error"] ?: @"Operation failed. Review the prerequisites and retry or recover."];return;}
if([result[@"manager_online_prepared"] boolValue]){[self presentManagerReview:result];return;}
        if([arguments containsObject:@"manager-prepare"]){
            self.otherManagerApplication=[result[@"other_manager_application"] isKindOfClass:NSString.class] ? result[@"other_manager_application"] : nil;
            if([self handlePendingUpdate:result])return;
            if([result[@"manager_ready"] boolValue]){
                if([result[@"manager_update_completed"] boolValue])self.managerOutcome=@"updated";
                self.pendingRuntimeWarning=[result[@"runtime_warning"] isKindOfClass:NSString.class] ? result[@"runtime_warning"] : nil;
                [self inspect];return;
            }
            BOOL replacing=[result[@"replaces_existing_manager"] boolValue];
            NSString *destination=[result[@"manager_application"] stringByAbbreviatingWithTildeInPath];
            NSAlert *review=[NSAlert new];
            review.messageText=replacing ? @"Replace Manager in your Applications folder?" : @"Install Manager in your Applications folder?";
            review.informativeText=[NSString stringWithFormat:@"Manager will reopen from %@. Your connection settings and drawings will stay as they are.",destination];
            [review addButtonWithTitle:replacing ? @"Replace and reopen" : @"Install and reopen"];[review addButtonWithTitle:@"Cancel"];
            if([review runModal]!=NSAlertFirstButtonReturn){
                [self discardManagerPreparation:result online:NO];return;
            }
            NSString *helper=[result[@"manager_stage"] stringByAppendingPathComponent:@"Contents/Helpers/inkscape-mcp-launcher"];
            NSTask *relocate=[NSTask new];relocate.executableURL=[NSURL fileURLWithPath:helper];relocate.arguments=@[@"manager-activate",@"--preparation",result[@"preparation_id"],@"--parent-pid",[NSString stringWithFormat:@"%d",getpid()],@"--install-dir",self.installation,@"--json"];
            relocate.standardInput=[NSFileHandle fileHandleWithNullDevice];relocate.standardOutput=[NSFileHandle fileHandleWithNullDevice];relocate.standardError=[NSFileHandle fileHandleWithNullDevice];
            NSError *launchError=nil;if(![relocate launchAndReturnError:&launchError]){
                self.discardFailure=launchError.localizedDescription;
                [self discardManagerPreparation:result online:NO];return;
            }
            [NSApp terminate:nil];return;
        }
        if([arguments containsObject:@"install-inspect"]){[self applyInspection:result];return;}
        if([arguments.firstObject isEqual:@"install-prepare"] || result[@"preparation_id"]){
            if(![arguments.firstObject isEqual:@"install-prepare"] || ![self matchesInstallationRequest:result]){
                self.preparation=nil;self.inspected=NO;
                [self setPhase:@"failed" message:@"The reviewed operation differs from your selection. Check the installation and retry."];return;
            }
            self.preparation=result[@"preparation_id"];
            NSString *review=[self installationReview:result];
            [self setPhase:@"prepared" message:review];
            NSAlert *details=[NSAlert new];
            details.messageText=self.configuring ? @"Review connection changes" : self.repairRequired ? @"Review repair" : @"Review installation";
            details.informativeText=review;
            if((self.configuring || self.repairRequired) && [result[@"changes"] count]){
                NSScrollView *files=[NSScrollView new];files.frame=NSMakeRect(0,0,420,112);files.hasVerticalScroller=YES;
                NSTextView *paths=[[NSTextView alloc] initWithFrame:files.contentView.bounds];
                paths.editable=NO;paths.verticallyResizable=YES;paths.autoresizingMask=NSViewWidthSizable;
                paths.string=[result[@"changes"] componentsJoinedByString:@"\n"];
                paths.accessibilityLabel=@"Files to change";files.documentView=paths;details.accessoryView=files;
            }
            [details addButtonWithTitle:@"Continue review"];[details runModal];return;
        }
        if([arguments containsObject:@"update"] && [arguments containsObject:@"--check"]){
            if([result[@"bootstrap_damaged"] boolValue]){self.repairRequired=YES;[self setPhase:@"damaged" message:@"Repair the launcher before updating components."];return;}
            NSDictionary *plan=result[@"plan"];
            NSString *components=[self componentReview:plan];
            if(![result[@"update_available"] boolValue]){[self setPhase:@"installed" message:components];return;}
            NSAlert *review=[NSAlert new];review.messageText=[NSString stringWithFormat:@"Update components from %@?",plan[@"release"]];
            review.informativeText=[components stringByAppendingString:@"\nThe verified release plan will be checked again before changes. Conflicts preserve the active installation."];
            [review addButtonWithTitle:@"Update now"];[review addButtonWithTitle:@"Cancel"];
            if([review runModal]==NSAlertFirstButtonReturn){NSMutableArray *activate=[arguments mutableCopy];[activate removeObject:@"--check"];[activate addObjectsFromArray:@[@"--release",plan[@"release"],@"--preparation",result[@"review_id"]]];[self run:activate request:nil];}else [self setPhase:@"installed" message:@"Update cancelled. The active components were preserved."];return;
        }
        if([arguments containsObject:@"install-recover"]){
            self.preparation=nil;
            if([result[@"manager_recovered"] boolValue])self.managerOutcome=@"restored";
            [self inspect];return;
        }
        if([arguments containsObject:@"install-activate"]){
            BOOL unchanged=[result[@"changed"] isEqual:@NO];
            if(self.repairRequired)self.completionMessage=@"Connection repaired. Reconnect the MCP server in your client.";
            else if(self.configuring)self.completionMessage=unchanged ? @"No settings changed. No client restart is needed." : @"Connection settings saved. Reconnect the MCP server in your client to load the changes.";
            else self.completionMessage=unchanged ? @"This installation is already up to date." : @"Installation complete. Reconnect the MCP server in your client.";
            if([result[@"skill_reload_required"] boolValue])self.completionMessage=[self.completionMessage stringByAppendingString:@" Reload the agent skill."];
            self.legacySource=nil;
            // Read the committed settings and registrations, including retained
            // roots and clients, instead of treating form values as saved.
            [self inspect];return;
        }
        if(result[@"runtime_build"]){
            [self showInstalled:result];self.updateAvailable=NO;
            if([result[@"bootstrap_damaged"] boolValue]){
                self.repairRequired=YES;
                [self setPhase:@"damaged" message:@"The launcher needs repair. Your installed versions will stay the same."];return;
            }
            self.available.stringValue=@"Check for updates on the selected channel.";
        }
        NSString *message=[result[@"client_reconnect_required"] boolValue] ? @"Reconnect the MCP server in your client to load the update." : @"No client restart is needed.";
        if([result[@"skill_reload_required"] boolValue])message=[message stringByAppendingString:@" Reload the agent skill."];
        if([result[@"skipped_skills"] count])message=[message stringByAppendingString:@" Skipped skills were preserved."];
        if([arguments containsObject:@"rollback"] || [arguments containsObject:@"update"]){
            self.completionMessage=message;self.updateHistory=nil;
            [self inspect];return;
        }
        [self setPhase:@"completed" message:message];
    });
}
- (void)applyInspection:(NSDictionary *)result {
    BOOL explicitRepair=self.inspectingRepair;self.inspectingRepair=NO;
    [self bindManagerContext];self.inspected=YES;
    NSString *completion=self.completionMessage;self.completionMessage=nil;
    NSInteger requestedChannel=self.channel.indexOfSelectedItem;
    self.updateHistory=[result[@"update_history"] isKindOfClass:NSArray.class] ? result[@"update_history"] : @[];
    self.installedComponents=result[@"installed"];self.managerRecoveryRequired=[result[@"manager_recovery_required"] boolValue];
    self.hasInstallation=result[@"installed"]!=nil;self.recoveryRequired=[result[@"recovery_required"] boolValue];self.configurationChanged=NO;self.updateAvailable=NO;self.clientDiscovery=result[@"clients"];
    self.repairKind=[result[@"repair_kind"] isKindOfClass:NSString.class] ? result[@"repair_kind"] : nil;
    self.removalRecoveryRequired=[result[@"removal_recovery_required"] isEqual:@YES];
    if(self.removalRecoveryRequired)self.legacySource=nil;
    if([result[@"profile_present"] isEqual:@YES])self.hasInstallation=YES;
    self.preparation=nil;self.repairRequired=([result[@"state"] isEqual:@"damaged"] || self.repairKind.length) && !self.recoveryRequired;
    if(self.repairRequired && self.legacySource)self.repairKind=@"unavailable";
    self.codex.state=self.hasInstallation ? NSControlStateValueOff : NSControlStateValueOn;
    self.claude.state=NSControlStateValueOff;
    for(NSDictionary *client in self.clientDiscovery){
        if(self.hasInstallation && [client[@"binding"][@"status"] isEqual:@"selected"]){
            if([client[@"name"] isEqual:@"codex"])self.codex.state=NSControlStateValueOn;
            if([client[@"name"] isEqual:@"claude"])self.claude.state=NSControlStateValueOn;
        }
    }
    self.skills.state=self.hasInstallation ? NSControlStateValueOff : NSControlStateValueOn;
    self.skills.title=self.hasInstallation ? @"Add missing agent skill" : @"Install agent skill";
    NSDictionary *installed=result[@"installed"];
    if(installed){[self showInstalled:installed];if(completion)[self.channel selectItemAtIndex:requestedChannel];}
    else {self.installed.stringValue=@"No verified runtime installed in this folder.";self.summary.stringValue=[result[@"state"] isEqualToString:@"legacy_found"] ? @"An existing installation is ready to upgrade." : @"Connect your SVG workspace to your AI tools.";}
    [self.candidates removeAllItems];[self.candidates addItemWithTitle:@"New installation"];
    for(NSString *path in result[@"candidates"]){[self.candidates addItemWithTitle:path];self.candidates.lastItem.representedObject=path;if([path isEqualToString:self.legacySource ?: self.installation])[self.candidates selectItem:self.candidates.lastItem];}
    if([result[@"workspace"] isKindOfClass:NSString.class] && ![result[@"workspace"] containsString:@":"]){self.workspace=result[@"workspace"];[self setPath:self.workspace label:self.workspaceLabel];}
    else {self.workspace=nil;self.workspaceLabel.stringValue=@"Choose the folder containing your SVG drawings.";self.workspaceLabel.toolTip=nil;}
    if([result[@"inkscape"] isKindOfClass:NSString.class] && !(self.hasInstallation && [result[@"saved_inkscape_missing"] boolValue])){self.inkscape=result[@"inkscape"];[self setPath:self.inkscape label:self.inkscapeLabel];}
    else {self.inkscape=nil;self.inkscapeLabel.stringValue=@"Inkscape 1.4+ is required. Choose the installed app.";self.inkscapeLabel.toolTip=nil;}
    self.savedWorkspace=self.workspace;self.savedInkscape=self.inkscape;
    NSString *message=self.hasInstallation ? @"Check for updates, or review changes to your setup." : !self.workspace ? @"Choose an SVG workspace to continue. Installation works offline." : !self.inkscape ? @"Choose Inkscape to continue. Your drawings will stay in their original folder." : @"Review your choices to verify the MCP connection before installing.";
    if(completion && self.configuring)message=completion;
    if(self.configuring && !self.inkscape)message=@"The saved Inkscape executable is missing. Choose the installed app to update this connection.";
    if(self.repairRequired && self.legacySource)message=@"Select the existing installation in Advanced and repair it before importing another setup.";
    else if([self.repairKind isEqual:@"unavailable"])message=result[@"diagnostic"] ?: @"Manager can’t safely repair this installation. Your files are unchanged.";
    else if(self.repairRequired && !self.inkscape)message=@"Choose Inkscape again to review a repair. Your drawings will stay in place.";
    else if([result[@"repair_receipt"] isEqual:@YES])message=@"The launcher needs to verify this connection again. Your versions will stay the same.";
    else if([self.repairKind isEqual:@"launcher"] || [installed[@"bootstrap_damaged"] boolValue])message=@"The launcher needs repair. Your installed versions will stay the same.";
    else if(self.recoveryRequired)message=@"An interrupted installation needs recovery. Choose Recover / retry.";
    else if([result[@"state"] isEqualToString:@"damaged"])message=@"This installation could not be verified. Recover it or select another installation in Advanced.";
    else if([result[@"choice_required"] boolValue] && !self.legacySource){message=@"Multiple installations were found. Choose the one to upgrade in Advanced.";self.advancedButton.state=NSControlStateValueOn;self.advancedCard.hidden=NO;}
    if(self.pendingRuntimeWarning){message=self.pendingRuntimeWarning;self.managerWarning=self.pendingRuntimeWarning;self.pendingRuntimeWarning=nil;}
    if([result[@"manager_update_error"] isKindOfClass:NSString.class])message=[NSString stringWithFormat:@"Manager update: %@",result[@"manager_update_error"]];
    [self setPhase:self.recoveryRequired || self.repairRequired ? @"damaged" : completion && self.configuring ? @"completed" : result[@"state"] ?: @"not_installed" message:message];
    if([result[@"manager_update_recovered"] boolValue])self.managerOutcome=@"restored";
    if(self.startupFailure && [self.managerOutcome isEqual:@"restored"]){self.managerWarning=self.startupFailure;self.startupFailure=nil;}
    if(self.removalRecoveryRequired){
        [self showManagerPage:nil];
        [self setPhase:@"damaged" message:@"Uninstall was interrupted. Review and restore your previous connection before continuing."];
        return;
    }
    if(self.managerRecoveryRequired){self.managerFailure=self.startupFailure ?: result[@"manager_update_error"];self.startupFailure=nil;[self showManagerPage:@"recovery"]; }
    else if(self.startupFailure){NSString *failure=self.startupFailure;self.startupFailure=nil;[self failManagerUpdate:failure];}
    else if(self.managerOutcome && !explicitRepair){if([result[@"manager_update_error"] isKindOfClass:NSString.class])self.managerWarning=result[@"manager_update_error"];[self showManagerPage:@"settings"];}
    if(!explicitRepair && !self.startupChecked && self.configuring && !self.recoveryRequired && !self.managerPage && !self.managerWarning && !self.legacySource && self.workspace && self.inkscape && ![result[@"saved_inkscape_missing"] boolValue]){
        [self showSettings:nil];
    }
    if(!self.startupChecked){NSString *saved=[[NSUserDefaults standardUserDefaults] stringForKey:@"UpdateChannel"] ?: [[NSUserDefaults standardUserDefaults] stringForKey:@"SelectedUpdateChannel"];if(saved)[self.channel selectItemAtIndex:[saved isEqualToString:@"stable"] ? 0 : 1];self.startupChecked=YES;}
    if(self.checksOnOpen)[self startUpdateCheck];
    else {
        self.available.stringValue=@"Choose Check updates to check for a newer version.";
        self.managerAvailable.stringValue=@"Automatic checks are off.";
        [self refreshUpdatePages];
    }
}
- (void)showInstalled:(NSDictionary *)result {
    self.installedComponents=result;
    self.hasInstallation=YES;self.rollbackAvailable=[result[@"rollback_available"] boolValue];
    self.summary.stringValue=@"Your local SVG connection";
    NSString *manager=[[NSBundle mainBundle] objectForInfoDictionaryKey:@"InkscapeMCPBuildID"] ?: @"unknown";
    NSString *managerDistribution=[[NSBundle mainBundle] objectForInfoDictionaryKey:@"InkscapeMCPDistribution"] ?: @"development";
    NSDictionary *signature=result[@"manager_helper_signing"];
    NSString *signing=[signature[@"status"] isEqualToString:@"developer_id_verified"] ? [NSString stringWithFormat:@"Developer ID verified (%@)",signature[@"team_id"]] : [signature[@"status"] isEqualToString:@"ad_hoc"] ? @"Development (ad-hoc)" : @"Not verified";
    self.installed.stringValue=[NSString stringWithFormat:@"Distribution: %@ · Manager distribution: %@\nRuntime: %@\nInstructions: %@ · content %@\nManager: %@\nLauncher: %@ · Compatibility: %@\nManager helper signing: %@ · Notarization: not checked on this Mac",result[@"distribution"],managerDistribution,result[@"runtime_build"],result[@"instructions_version"],result[@"instructions_content"] ?: @"not recorded",manager,[result[@"launcher_build"] isKindOfClass:NSString.class] ? result[@"launcher_build"] : @"unknown (upgrade to record)",result[@"launcher_version"],signing];
    if(result[@"channel"])[self.channel selectItemAtIndex:[result[@"channel"] isEqualToString:@"stable"] ? 0 : 1];
}
@end
int main(int argc,const char **argv){@autoreleasepool{NSApplication *app=[NSApplication sharedApplication];Manager *delegate=[Manager new];app.delegate=delegate;[app setActivationPolicy:NSApplicationActivationPolicyRegular];[app run];}return 0;}
