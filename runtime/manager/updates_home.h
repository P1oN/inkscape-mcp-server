// The two release channels may finish independently. An unfinished or failed
// lookup must never turn into a successful "up to date" result.
- (BOOL)checksOnOpen {
    return ![[NSUserDefaults standardUserDefaults] boolForKey:@"DisableStartupUpdateChecks"];
}
- (void)toggleChecksOnOpen:(NSButton *)button {
    [[NSUserDefaults standardUserDefaults] setBool:button.state!=NSControlStateValueOn forKey:@"DisableStartupUpdateChecks"];
}
- (void)refreshUpdatePages {
    if([self.managerPage isEqual:@"settings"] || [self.managerPage isEqual:@"versions"])[self renderManagerPage];
}
- (void)versions:(id)sender {
    if(!self.running && !self.managerReview)[self showManagerPage:@"versions"];
}
- (void)reviewConnection:(id)sender {
    if(self.running || !self.inspected || self.preparation || self.recoveryRequired || !self.reviewingUpdate)return;
    [self backToConnection:sender];
    [self both:sender];
}
- (void)settingsPrimary:(id)sender {
    if(self.running || self.managerReview || self.checkTask || self.managerCheckTask)return;
    if(self.preparation || self.recoveryRequired || !self.inspected){[self backToConnection:sender];return;}
    if(!self.managerOffer || !self.reviewingUpdate){
        if(self.managerOffer)[self updateManager:sender];
        else if(self.reviewingUpdate)[self reviewConnection:sender];
        else if(self.updateAvailable || self.recoveryRequired || self.repairRequired)[self backToConnection:sender];
        else [self startUpdateCheck];
        return;
    }
    NSAlert *choice=[NSAlert new];choice.messageText=@"Which update would you like to review?";
    choice.informativeText=@"After a connection update, reconnect your AI tools. A Manager update restarts only this app.";
    [choice addButtonWithTitle:@"Connection"];[choice addButtonWithTitle:@"Manager"];[choice addButtonWithTitle:@"Cancel"];
    NSUInteger generation=self.generation;
    [choice beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse response){
        if(generation!=self.generation || ![self.managerPage isEqual:@"settings"])return;
        if(response==NSAlertFirstButtonReturn)[self reviewConnection:sender];
        if(response==NSAlertSecondButtonReturn)[self updateManager:sender];
    }];
}
- (BOOL)unresolvedVersion {
    id plan=self.componentCheck[@"plan"];
    if(plan && ![plan isKindOfClass:NSDictionary.class])return YES;
    return self.unknownManagerVersion || [self unresolvedComponent:plan[@"runtime"]] ||
        [self unresolvedComponent:plan[@"instructions"]];
}
- (void)renderUpdatesHome {
    self.summary.stringValue=@"Software updates";
    BOOL checking=self.checkTask || self.managerCheckTask;
    BOOL error=self.componentCheckError || self.managerCheckError || self.unresolvedVersion;
    BOOL known=self.componentCheck && self.managerCheckResult && !error;
    BOOL offered=self.managerOffer || self.updateAvailable;
    BOOL blocked=self.recoveryRequired || self.repairRequired || self.preparation;
    NSString *heading=@"Check for updates",*detail=@"Find out if a newer version is available.",*action=@"Check now";
    NSString *symbol=@"arrow.clockwise.circle.fill";
    NSColor *color=[NSColor colorWithSRGBRed:0.39 green:0.30 blue:0.82 alpha:1];
    if(checking){
        heading=@"Checking for updates…";detail=@"You can keep working while Manager checks.";action=@"Checking…";
    }else if(!self.inspected || self.recoveryRequired || (blocked && (!self.managerOffer || self.preparation))){
        heading=self.preparation ? @"Finish your review" : @"Your connection needs attention";
        detail=self.preparation ? @"Confirm or cancel your changes first." : @"Return to connection settings to continue.";
        symbol=@"exclamationmark.circle.fill";color=NSColor.systemOrangeColor;action=@"Back to connection";
    }else if(offered){
        symbol=@"arrow.up.circle.fill";heading=self.managerOffer && self.updateAvailable ? @"Updates available" : @"Update available";
        detail=self.managerOffer && self.updateAvailable ? @"Updates are ready for your connection and Manager." :
            self.managerOffer ? @"A new version of Manager is available." : @"An update is ready for your connection.";
        action=@"Review updates…";
        if(error)detail=[detail stringByAppendingString:@" Some checks failed."];
        if(!self.managerOffer && !self.reviewingUpdate){
            detail=self.hasInstallation ? @"Save your settings before updating." : @"Install the connection before updating it.";
            action=@"Back to connection";
        }
    }else if(error){
        symbol=@"exclamationmark.circle.fill";color=NSColor.systemOrangeColor;
        heading=@"Couldn’t check for updates";detail=@"See Versions and history for details.";action=@"Try again";
    }else if(known){
        symbol=@"checkmark.circle.fill";color=NSColor.systemGreenColor;
        heading=self.manualConnection ? @"No updates available" : self.localManager ? @"Your connection is up to date" : @"You’re up to date";
        action=@"Check again";
        NSDateFormatter *time=[NSDateFormatter new];time.timeStyle=NSDateFormatterShortStyle;
        detail=self.manualConnection ? @"Local builds are updated manually." :
            [NSString stringWithFormat:@"Last checked at %@",[time stringFromDate:self.lastUpdateCheck]];
        if(self.otherManagerApplication.length)detail=@"Two copies of Manager found. See Versions and history.";
    }
    if(self.managerWarning.length)detail=self.managerWarning;
    else if(self.managerOutcome && !checking){
        NSString *outcome=[self.managerOutcome isEqual:@"restored"] ? @"Previous Manager restored." : @"Manager updated.";
        detail=[NSString stringWithFormat:@"%@ %@",outcome,detail];
    }

    NSImage *image=[NSImage imageWithSystemSymbolName:symbol accessibilityDescription:heading];
    NSImageView *badge=[NSImageView imageViewWithImage:[image imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithPointSize:56 weight:NSFontWeightRegular]]];
    badge.contentTintColor=color;badge.imageScaling=NSImageScaleProportionallyUpOrDown;
    [badge.heightAnchor constraintEqualToConstant:58].active=YES;
    NSTextField *title=managerLabel(heading,26,NSColor.labelColor);title.identifier=@"update-status";
    title.font=[NSFont systemFontOfSize:26 weight:NSFontWeightSemibold];title.alignment=NSTextAlignmentCenter;
    NSTextField *description=managerLabel(detail,15,NSColor.secondaryLabelColor);description.alignment=NSTextAlignmentCenter;
    self.pageManagerAction=[ManagerUpdateButton buttonWithTitle:action target:self action:@selector(settingsPrimary:)];
    self.pageManagerAction.bordered=NO;self.pageManagerAction.alignment=NSTextAlignmentCenter;
    [self.pageManagerAction.heightAnchor constraintEqualToConstant:40].active=YES;
    [self.pageManagerAction.widthAnchor constraintGreaterThanOrEqualToConstant:190].active=YES;
    NSStackView *status=managerStack(@[badge,title,description,self.pageManagerAction],NSUserInterfaceLayoutOrientationVertical,10);
    status.alignment=NSLayoutAttributeCenterX;
    [status setCustomSpacing:16 afterView:badge];[status setCustomSpacing:20 afterView:description];
    managerFill(description,status);

    NSButton *automatic=[NSButton checkboxWithTitle:@"Check for updates when Manager opens" target:self action:@selector(toggleChecksOnOpen:)];
    automatic.identifier=@"check-on-launch";automatic.state=self.checksOnOpen ? NSControlStateValueOn : NSControlStateValueOff;
    NSButton *again=[self pageButton:@"Check again" action:@selector(check:)];
    again.bordered=NO;again.contentTintColor=NSColor.controlAccentColor;again.hidden=!offered || checking || blocked;
    NSStackView *preference=managerStack(@[automatic,managerSpacer(),again],NSUserInterfaceLayoutOrientationHorizontal,12);
    NSBox *division=[NSBox new];division.boxType=NSBoxSeparator;
    NSButton *more=[self pageButton:@"Versions and history" action:@selector(versions:)];
    more.bordered=NO;more.alignment=NSTextAlignmentLeft;more.identifier=@"versions";
    NSButton *arrow=[NSButton buttonWithImage:[NSImage imageWithSystemSymbolName:@"chevron.right" accessibilityDescription:@"Versions and history"] target:self action:@selector(versions:)];
    arrow.bordered=NO;
    NSStackView *navigation=managerStack(@[more,arrow],NSUserInterfaceLayoutOrientationHorizontal,8);
    [more setContentHuggingPriority:1 forOrientation:NSLayoutConstraintOrientationHorizontal];
    NSStackView *options=managerStack(@[preference,division,navigation],NSUserInterfaceLayoutOrientationVertical,13);
    for(NSView *v in options.arrangedSubviews)managerFill(v,options);
    NSBox *card=managerCard(options);

    self.pagePrimary=[self pageButton:@"Done" action:@selector(backToConnection:)];
    self.pageSecondary=[self pageButton:@"Check connection…" action:@selector(checkConnection:)];
    [self.pagePrimary.widthAnchor constraintGreaterThanOrEqualToConstant:98].active=YES;
    [self.pageSecondary.widthAnchor constraintGreaterThanOrEqualToConstant:166].active=YES;
    NSStackView *buttons=managerStack(@[self.pageSecondary,managerSpacer(),self.pagePrimary],NSUserInterfaceLayoutOrientationHorizontal,16);
    NSBox *rule=[NSBox new];rule.boxType=NSBoxSeparator;
    NSStackView *footer=managerStack(@[rule,buttons],NSUserInterfaceLayoutOrientationVertical,19);
    managerFill(rule,footer);managerFill(buttons,footer);
    NSView *panel=self.managerPanel;
    for(NSView *v in @[status,card,footer]){
        v.translatesAutoresizingMaskIntoConstraints=NO;[panel addSubview:v];
        [v.leadingAnchor constraintEqualToAnchor:panel.leadingAnchor].active=YES;
        [v.trailingAnchor constraintEqualToAnchor:panel.trailingAnchor].active=YES;
    }
    NSLayoutConstraint *center=[status.centerYAnchor constraintEqualToAnchor:panel.centerYAnchor constant:-102];
    center.priority=NSLayoutPriorityDefaultHigh;
    [NSLayoutConstraint activateConstraints:@[center,[status.topAnchor constraintGreaterThanOrEqualToAnchor:panel.topAnchor],
        [card.topAnchor constraintEqualToAnchor:status.bottomAnchor constant:42],
        [footer.topAnchor constraintGreaterThanOrEqualToAnchor:card.bottomAnchor constant:20],
        [footer.bottomAnchor constraintEqualToAnchor:panel.bottomAnchor]]];
    [self refreshControls];
}
