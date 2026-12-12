// The launcher owns the reviewed profile transaction. Only the running
// user-installed application may offer to put its own bundle in the Trash.
- (id)removableBundleIdentity {
    NSString *path=NSBundle.mainBundle.bundlePath;
    NSString *expected=[managerHome() stringByAppendingPathComponent:@"Applications/Inkscape MCP Manager.app"];
    if(![NSBundle.mainBundle.bundleIdentifier isEqual:@"org.inkscape-mcp.manager"] ||
       ![path isEqual:expected] || ![path.stringByResolvingSymlinksInPath isEqual:path])return nil;
    id identifier=nil;
    NSURL *url=[NSURL fileURLWithPath:path isDirectory:YES];
    if(![url getResourceValue:&identifier forKey:NSURLFileResourceIdentifierKey error:NULL])return nil;
    return identifier;
}
- (void)helperLaunchFailed:(NSString *)message manager:(BOOL)manager removal:(BOOL)removal {
    self.quitAfterDiscard=NO;self.discardFailure=nil;self.discardingAtStartup=NO;self.retryRelocation=NO;
    if(removal)[self removalFailed:message];
    else if(manager)[self failManagerUpdate:message];
    else [self setPhase:@"failed" message:message];
}
- (void)removalFailed:(NSString *)message {
    self.removalIncludesApp=NO;
    NSAlert *alert=[NSAlert new];alert.messageText=@"Couldn’t complete removal";
    alert.informativeText=message;[alert runModal];
    [self showManagerPage:nil];[self inspect];
}
- (void)uninstallConnection:(id)sender {
    if(![self.managerPage isEqual:@"versions"] || !self.inspected || !self.hasInstallation ||
       self.recoveryRequired || self.running || self.managerReview || self.preparation ||
       self.window.attachedSheet || self.legacySource || self.diagnosticTask)return;
    self.removalIncludesApp=NO;self.recoveringRemoval=NO;
    [self run:@[@"uninstall"] request:nil];
}
- (BOOL)validRemovalReview:(NSDictionary *)plan {
    NSString *token=plan[@"review_id"];
    if(![token isKindOfClass:NSString.class] || token.length!=64 ||
       [token rangeOfCharacterFromSet:[NSCharacterSet characterSetWithCharactersInString:@"0123456789abcdef"].invertedSet].location!=NSNotFound ||
       ![plan[@"uninstalled"] isEqual:@NO] || ![plan[@"installation"] isEqual:self.installation] ||
       ![plan[@"archive"] isKindOfClass:NSString.class] || ![plan[@"archive"] isAbsolutePath])return NO;
    for(NSString *key in @[@"clients",@"client_paths",@"skills",@"preserved_clients",@"preserved_skills"]){
        if(![plan[key] isKindOfClass:NSArray.class])return NO;
        for(id item in plan[key])if(![item isKindOfClass:NSString.class])return NO;
    }
    for(NSString *name in plan[@"clients"])if(![@[@"codex",@"claude"] containsObject:name])return NO;
    for(NSString *path in plan[@"client_paths"])if(!path.isAbsolutePath)return NO;
    if(plan[@"recovery_required"] && ![plan[@"recovery_required"] isKindOfClass:NSNumber.class])return NO;
    return YES;
}
- (NSAlert *)removalPrompt:(NSDictionary *)plan {
    NSAlert *alert=[NSAlert new];
    if([plan[@"recovery_required"] isEqual:@YES]){
        alert.messageText=@"Restore the interrupted connection?";
        alert.informativeText=@"Uninstall didn’t finish. Restore the previous client settings and skills from the private backup. Manager and your drawings will stay in place.";
        [alert addButtonWithTitle:@"Cancel"];
        [alert addButtonWithTitle:@"Restore connection"];
        [alert addButtonWithTitle:@"Review file locations…"];
        return alert;
    }
    alert.messageText=@"Uninstall Inkscape MCP?";
    NSMutableArray *clients=[NSMutableArray new];
    if([plan[@"clients"] containsObject:@"codex"])[clients addObject:@"Codex"];
    if([plan[@"clients"] containsObject:@"claude"])[clients addObject:@"Claude Code"];
    NSString *disconnect=clients.count ? [NSString stringWithFormat:@"Disconnect %@ and remove",[clients componentsJoinedByString:@" and "]] : @"Remove";
    NSString *skills=[plan[@"skills"] count] ? @" and its managed skills" : @"";
    NSString *preserved=[plan[@"preserved_skills"] count] ? @" Edited or unverified skills will stay in place." : @"";
    alert.informativeText=[NSString stringWithFormat:@"%@ the local connection%@.%@\n\nYour drawings and Inkscape stay on this Mac. A private backup keeps your previous setup.",disconnect,skills,preserved];
    NSButton *cancel=[alert addButtonWithTitle:@"Cancel"];cancel.keyEquivalent=@"\r";
    NSButton *remove=[alert addButtonWithTitle:@"Uninstall"];remove.hasDestructiveAction=YES;remove.keyEquivalent=@"";
    [alert addButtonWithTitle:@"Review file locations…"];
    if([self.launchBundleID isEqual:[self removableBundleIdentity]]){
        alert.showsSuppressionButton=YES;alert.suppressionButton.title=@"Also move Manager to the Trash";
        alert.suppressionButton.state=NSControlStateValueOn;
    }
    return alert;
}
- (BOOL)confirmRemoval:(NSDictionary *)plan {
    NSAlert *alert=[self removalPrompt:plan];
    for(;;){
        NSModalResponse answer=[alert runModal];
        if(answer==NSAlertSecondButtonReturn){
            self.removalIncludesApp=alert.showsSuppressionButton && alert.suppressionButton.state==NSControlStateValueOn;
            return YES;
        }
        if(answer!=NSAlertThirdButtonReturn)return NO;
        NSAlert *paths=[NSAlert new];paths.messageText=@"Review file locations";
        NSMutableArray *items=[NSMutableArray arrayWithObjects:@"Connection",self.installation,nil];
        if([plan[@"client_paths"] count]){[items addObject:@"\nClient settings"];[items addObjectsFromArray:plan[@"client_paths"]];}
        if([plan[@"skills"] count]){[items addObject:@"\nManaged skills"];[items addObjectsFromArray:plan[@"skills"]];}
        [items addObjectsFromArray:@[@"\nPrivate backup",plan[@"archive"]]];
        if(alert.showsSuppressionButton && alert.suppressionButton.state==NSControlStateValueOn)
            [items addObjectsFromArray:@[@"\nMove to Trash",NSBundle.mainBundle.bundlePath]];
        paths.informativeText=[items componentsJoinedByString:@"\n"];
        [paths addButtonWithTitle:@"Back"];[paths runModal];
    }
}
- (void)finishRemovalStep:(NSDictionary *)plan arguments:(NSArray *)args {
    if(args.count==1){
        if(![self validRemovalReview:plan]){[self removalFailed:@"Manager couldn’t verify the removal plan."];return;}
        if(self.removalRecoveryRequired && ![plan[@"recovery_required"] isEqual:@YES]){
            [self inspect];return;
        }
        if(![plan[@"can_apply"] isEqual:@YES] || ![plan[@"active_connections"] isEqual:@NO]){
            NSAlert *busy=[NSAlert new];busy.messageText=@"Close active connections first";
            busy.informativeText=@"Quit the AI apps using Inkscape MCP, then try again. You can keep Inkscape open.";
            [busy addButtonWithTitle:@"Cancel"];[busy addButtonWithTitle:@"Check again"];
            if([busy runModal]==NSAlertSecondButtonReturn){
                if(self.removalRecoveryRequired)[self recover:nil];else [self uninstallConnection:nil];
            }
            else [self setPhase:@"ready" message:@"No changes made."];
            return;
        }
        NSUInteger generation=self.generation;
        if([self confirmRemoval:plan] && generation==self.generation && [self.installation isEqual:plan[@"installation"]]){
            self.recoveringRemoval=[plan[@"recovery_required"] isEqual:@YES];
            if(self.recoveringRemoval)self.removalIncludesApp=NO;
            [self run:@[@"uninstall",@"--preparation",plan[@"review_id"]] request:nil];
        }else {self.removalIncludesApp=NO;[self setPhase:@"ready" message:@"Removal cancelled."];}
        return;
    }
    if(![plan[@"uninstalled"] isEqual:@(!self.recoveringRemoval)] ||
       (self.recoveringRemoval && ![plan[@"recovered"] isEqual:@YES]) || ![plan[@"installation"] isEqual:self.installation] ||
       ![plan[@"review_id"] isEqual:args.lastObject] || ![plan[@"archive"] isKindOfClass:NSString.class]){
        [self removalFailed:@"Manager couldn’t verify the result."];return;
    }
    if(self.recoveringRemoval){
        self.recoveringRemoval=NO;self.removalRecoveryRequired=NO;
        self.completionMessage=@"Previous connection restored. Reconnect your MCP client.";
        [self showManagerPage:nil];[self inspect];return;
    }
    BOOL trash=self.removalIncludesApp;self.removalIncludesApp=NO;
    NSString *backup=plan[@"archive"];
    [[NSUserDefaults standardUserDefaults] removeObjectForKey:@"InstallationDirectory"];
    if(trash && [self.launchBundleID isEqual:[self removableBundleIdentity]] &&
       [NSFileManager.defaultManager trashItemAtURL:NSBundle.mainBundle.bundleURL resultingItemURL:NULL error:NULL]){
        if(!self.otherManagerApplication)
            [NSUserDefaults.standardUserDefaults removePersistentDomainForName:@"org.inkscape-mcp.manager"];
        [NSApp terminate:nil];return;
    }
    NSAlert *done=[NSAlert new];
    done.messageText=trash ? @"Connection removed. Manager is still installed." : @"Connection removed";
    done.informativeText=[NSString stringWithFormat:@"%@Your previous setup is in %@.",trash ? @"Quit Manager and move it to the Trash in Finder. " : @"",backup.stringByAbbreviatingWithTildeInPath];
    [done addButtonWithTitle:@"Done"];[done addButtonWithTitle:@"Show backup"];
    if([done runModal]==NSAlertSecondButtonReturn)[NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[[NSURL fileURLWithPath:backup]]];
    [self showManagerPage:nil];[self selectPath:[managerHome() stringByAppendingPathComponent:@"Library/Application Support/inkscape-mcp"]];
}
