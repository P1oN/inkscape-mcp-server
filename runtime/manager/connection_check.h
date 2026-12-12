// The helper checks the saved setup. It cannot see an open client's session.
static NSDictionary *managerConnectionSummary(id report) {
    NSDictionary *unavailable=@{@"status":@"unavailable",@"title":@"Couldn’t finish the check",
                                @"detail":@"Try again. If the problem continues, reopen Manager."};
    if(![report isKindOfClass:NSDictionary.class] || ![report[@"checks"] isKindOfClass:NSArray.class])return unavailable;
    NSArray *names=@[@"installation",@"inkscape",@"workspace",@"launcher",@"runtime",@"signature",@"receipt",@"codex",@"claude",@"mcp"];
    NSMutableDictionary *states=[NSMutableDictionary new];
    NSString *installationIssue=nil;
    for(id check in report[@"checks"]){
        if(![check isKindOfClass:NSDictionary.class])return unavailable;
        NSString *name=check[@"name"],*status=check[@"status"];
        if(![name isKindOfClass:NSString.class] || ![status isKindOfClass:NSString.class] ||
           ![names containsObject:name] || states[name] || ![@[@"ok",@"warning",@"error",@"skipped"] containsObject:status])return unavailable;
        states[name]=status;
        if([name isEqual:@"installation"])installationIssue=check[@"detail"];
    }
    // Use a single next step. Never display process output, paths or raw errors.
    if([states.allValues containsObject:@"error"]){
        if(![report[@"status"] isEqual:@"error"])return unavailable;
        NSString *detail=nil;
        if([states[@"installation"] isEqual:@"error"]){
            if([installationIssue isEqual:@"An update is unfinished. Recover the installation first."])
                detail=@"Reopen Manager, then choose Recover / retry to finish the interrupted update.";
            else if([installationIssue isEqual:@"Inspection timed out. Check folder access and retry."])
                detail=@"The check timed out. Make sure the installation folder is available and try again.";
            else detail=@"Check the installation folder and finish setup on the connection screen.";
        }else if([states[@"inkscape"] isEqual:@"error"])detail=@"Inkscape MCP couldn’t find Inkscape. Choose the app again to restore the connection.";
        else if([states[@"workspace"] isEqual:@"error"])detail=@"Make sure Manager can open your saved workspace folders.";
        else if([states[@"mcp"] isEqual:@"error"])detail=@"Inkscape MCP didn’t respond. Try again or review your setup on the connection screen.";
        else detail=@"Manager couldn’t verify the installation. Review repair options on the connection screen.";
        return @{@"status":@"error",@"title":@"Your connection needs attention",@"detail":detail};
    }
    if([states.allValues containsObject:@"warning"]){
        if(![report[@"status"] isEqual:@"warning"])return unavailable;
        BOOL codex=[states[@"codex"] isEqual:@"warning"],claude=[states[@"claude"] isEqual:@"warning"];
        NSString *detail=@"Manager couldn’t verify this installation. Review your setup on the connection screen.";
        if([states[@"mcp"] isEqual:@"ok"] && (codex || claude)){
            NSString *client=codex && claude ? @"Codex or Claude Code" : codex ? @"Codex" : @"Claude Code";
            detail=[NSString stringWithFormat:@"Inkscape MCP responded. Review your settings for %@ on the connection screen.",client];
        }
        return @{@"status":@"warning",@"title":@"Check your connection settings",@"detail":detail};
    }
    if(![report[@"status"] isEqual:@"ok"] || states.count!=names.count)return unavailable;
    for(NSString *name in names){
        if(![name isEqual:@"codex"] && ![name isEqual:@"claude"] && ![states[name] isEqual:@"ok"])return unavailable;
    }
    BOOL codex=[states[@"codex"] isEqual:@"ok"],claude=[states[@"claude"] isEqual:@"ok"];
    if(!codex && !claude)return unavailable;
    NSString *client=codex && claude ? @"Codex and Claude Code" : codex ? @"Codex" : @"Claude Code";
    return @{@"status":@"ok",@"title":@"Your connection is working",
             @"detail":[NSString stringWithFormat:@"Inkscape MCP responded. Your saved settings for %@ match this installation.",client]};
}

- (void)showConnectionSummary:(NSDictionary *)summary inSheet:(NSWindow *)sheet {
    NSView *content=sheet.contentView;
    for(NSView *view in content.subviews.copy)[view removeFromSuperview];
    NSView *indicator;
    if(summary){
        BOOL ok=[summary[@"status"] isEqual:@"ok"];
        NSImageView *symbol=[NSImageView imageViewWithImage:[NSImage imageWithSystemSymbolName:ok ? @"checkmark.circle.fill" : @"exclamationmark.circle.fill" accessibilityDescription:nil]];
        symbol.symbolConfiguration=[NSImageSymbolConfiguration configurationWithPointSize:34 weight:NSFontWeightRegular];
        symbol.contentTintColor=ok ? NSColor.systemGreenColor : NSColor.systemOrangeColor;
        indicator=symbol;
    }else{
        NSProgressIndicator *progress=[NSProgressIndicator new];
        progress.style=NSProgressIndicatorStyleSpinning;progress.controlSize=NSControlSizeLarge;
        [progress startAnimation:nil];indicator=progress;
    }
    NSTextField *title=managerLabel(summary[@"title"] ?: @"Checking your connection…",20,NSColor.labelColor);
    title.font=[NSFont systemFontOfSize:20 weight:NSFontWeightSemibold];
    NSTextField *detail=managerLabel(summary[@"detail"] ?: @"Checking your saved settings and testing Inkscape MCP.",13,NSColor.secondaryLabelColor);
    title.alignment=detail.alignment=NSTextAlignmentCenter;
    NSStackView *status=managerStack(@[indicator,title,detail],NSUserInterfaceLayoutOrientationVertical,10);
    status.alignment=NSLayoutAttributeCenterX;managerFill(detail,status);
    NSButton *close=[self pageButton:summary ? @"Done" : @"Cancel" action:@selector(closeConnectionCheck:)];
    close.keyEquivalent=summary ? @"\r" : @"\033";
    [close.widthAnchor constraintGreaterThanOrEqualToConstant:90].active=YES;
    NSStackView *actions=managerStack(@[managerSpacer(),close],NSUserInterfaceLayoutOrientationHorizontal,12);
    if(summary)[actions insertArrangedSubview:[self pageButton:@"Check again" action:@selector(retryConnectionCheck:)] atIndex:0];
    if(!self.preparation && !self.managerReview && !self.running &&
       [@[@"warning",@"error"] containsObject:summary[@"status"] ?: @""]){
        NSButton *repair=[self pageButton:@"Repair connection…" action:@selector(reviewConnectionRepair:)];
        repair.identifier=@"repair-connection";
        [self stylePrimary:repair];[actions addArrangedSubview:repair];
    }
    for(NSView *view in @[status,actions]){
        view.translatesAutoresizingMaskIntoConstraints=NO;[content addSubview:view];
        [view.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:24].active=YES;
        [view.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-24].active=YES;
    }
    [status.topAnchor constraintEqualToAnchor:content.topAnchor constant:26].active=YES;
    [actions.bottomAnchor constraintEqualToAnchor:content.bottomAnchor constant:-20].active=YES;
    [status.bottomAnchor constraintLessThanOrEqualToAnchor:actions.topAnchor constant:-18].active=YES;
    [sheet makeFirstResponder:close];
    if(summary)NSAccessibilityPostNotificationWithUserInfo(NSApp,NSAccessibilityAnnouncementRequestedNotification,
        @{NSAccessibilityAnnouncementKey:[NSString stringWithFormat:@"%@. %@",title.stringValue,detail.stringValue],
          NSAccessibilityPriorityKey:@(NSAccessibilityPriorityMedium)});
}

- (void)runConnectionCheckInSheet:(NSWindow *)sheet {
    if(self.diagnosticTask || ![self.managerPage isEqual:@"settings"] || !self.pageSecondary.enabled)return;
    [self showConnectionSummary:nil inSheet:sheet];
    NSString *installation=[self.installation copy];
    NSUInteger generation=self.generation;
    NSTask *task=[NSTask new];
    task.executableURL=[NSBundle.mainBundle.bundleURL URLByAppendingPathComponent:@"Contents/Helpers/inkscape-mcp-launcher"];
    task.arguments=@[@"connection-check",@"--json",@"--install-dir",installation ?: @""];
    NSPipe *output=[NSPipe pipe];task.standardOutput=output;
    task.standardInput=task.standardError=[NSFileHandle fileHandleWithNullDevice];
    NSError *error=nil;
    if(!installation.isAbsolutePath || ![task launchAndReturnError:&error]){
        [self showConnectionSummary:managerConnectionSummary(nil) inSheet:sheet];
        return;
    }
    self.diagnosticTask=task;[self refreshControls];
    __block BOOL timedOut=NO;
    NSTimeInterval deadline=NSProcessInfo.processInfo.systemUptime+24;
    managerTaskDeadline(task,22,2,^BOOL{return self.diagnosticTask==task;},^{timedOut=YES;});
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY,0),^{
        NSData *data=managerReadOutput(output.fileHandleForReading,task,deadline,nil);
        [task waitUntilExit];
        NSDictionary *result=task.terminationStatus==0 ? managerResponse(data) : nil;
        dispatch_async(dispatch_get_main_queue(),^{
            if(self.diagnosticTask!=task)return;
            self.diagnosticTask=nil;[self refreshControls];
            if(self.window.attachedSheet!=sheet)return;
            if(generation!=self.generation || ![installation isEqual:self.installation] || ![self.managerPage isEqual:@"settings"]){
                [self.window endSheet:sheet];return;
            }
            NSDictionary *summary=timedOut ? @{@"title":@"The check timed out",@"detail":@"Make sure the installation folder is available and try again."} : managerConnectionSummary(result);
            [self showConnectionSummary:summary inSheet:sheet];
        });
    });
}

- (void)checkConnection:(id)sender {
    if(self.window.attachedSheet || self.diagnosticTask || !self.pageSecondary.enabled || ![self.managerPage isEqual:@"settings"])return;
    NSWindow *sheet=[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,464,236) styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
    sheet.title=@"Check connection";
    [self.window beginSheet:sheet completionHandler:nil];
    [self runConnectionCheckInSheet:sheet];
}

- (void)reviewConnectionRepair:(NSButton *)sender {
    if(!sender.window || sender.window!=self.window.attachedSheet || self.running || self.diagnosticTask ||
       self.managerReview || self.preparation || ![self.managerPage isEqual:@"settings"])return;
    [self.window endSheet:sender.window];
    [self backToConnection:nil];
    self.inspectingRepair=YES;
    // Reinspect before choosing a repair. A diagnostic is never consent to write.
    [self inspect];
}

- (void)retryConnectionCheck:(NSButton *)sender {
    if(sender.window && sender.window==self.window.attachedSheet)[self runConnectionCheckInSheet:sender.window];
}

- (void)closeConnectionCheck:(NSButton *)sender {
    NSWindow *sheet=sender.window;
    if(!sheet || sheet!=self.window.attachedSheet)return;
    NSTask *task=self.diagnosticTask;
    if(task)managerTaskDeadline(task,0,1,^BOOL{return self.diagnosticTask==task;},^{});
    [self.window endSheet:sheet];
}
