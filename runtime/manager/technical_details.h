// Compact presentation only. Full identities remain bound to their original values.
- (NSString *)componentIdentityState {
    return [self.state isEqual:@"not_installed"] ? @"Not installed" : @"Not verified";
}
- (NSString *)runtimeOrigin {
    id origin=self.installedComponents[@"runtime_distribution"];
    if(![origin isKindOfClass:NSString.class] || ![origin length])return @"Installed";
    if([origin isEqual:@"local-candidate"])return @"Local build";
    return [origin isEqual:@"bundled"] ? @"Bundled" : [NSString stringWithFormat:@"From %@",origin];
}
- (NSView *)componentCell:(NSString *)title detail:(NSString *)detail monospaced:(BOOL)monospaced {
    NSTextField *primary=managerLabel(title,13,NSColor.labelColor);primary.font=[NSFont systemFontOfSize:13 weight:NSFontWeightMedium];
    primary.maximumNumberOfLines=1;primary.lineBreakMode=NSLineBreakByTruncatingMiddle;primary.selectable=YES;primary.toolTip=title;
    NSTextField *secondary=managerLabel(detail,11,NSColor.secondaryLabelColor);secondary.selectable=YES;
    secondary.maximumNumberOfLines=1;secondary.lineBreakMode=NSLineBreakByTruncatingMiddle;secondary.toolTip=detail;
    if(monospaced)secondary.font=[NSFont monospacedSystemFontOfSize:11 weight:NSFontWeightRegular];
    NSStackView *cell=managerStack(@[primary,secondary],NSUserInterfaceLayoutOrientationVertical,4);
    managerFill(primary,cell);managerFill(secondary,cell);return cell;
}
- (NSURL *)releaseNotesURL:(id)tag {
    if(![tag isKindOfClass:NSString.class] || [tag length]>32)return nil;
    NSString *pattern=@"\\Av(?:0|[1-9][0-9]*)(?:\\.(?:0|[1-9][0-9]*)){2}(?:-(?:alpha|beta|rc)(?:\\.(?:0|[1-9][0-9]*))?)?\\z";
    if([tag rangeOfString:pattern options:NSRegularExpressionSearch].location==NSNotFound)return nil;
    return [NSURL URLWithString:[@"https://github.com/P1oN/inkscape-mcp-server/releases/tag/" stringByAppendingString:tag]];
}
- (void)openReleaseNotes:(id)sender {
    id tag=[sender isKindOfClass:NSMenuItem.class] ? [sender representedObject] : [[sender cell] representedObject];
    if([tag isKindOfClass:NSArray.class]){
        NSMenu *menu=[NSMenu new];
        for(NSString *version in tag){
            if(![self releaseNotesURL:version])continue;
            NSMenuItem *item=[menu addItemWithTitle:[NSString stringWithFormat:@"Release notes for %@",version] action:@selector(openReleaseNotes:) keyEquivalent:@""];
            item.representedObject=version;item.target=self;
        }
        [menu popUpMenuPositioningItem:nil atLocation:NSZeroPoint inView:sender];
        return;
    }
    NSURL *url=[self releaseNotesURL:tag];
    if(url && ![NSWorkspace.sharedWorkspace openURL:url]){
        NSAlert *alert=[NSAlert new];alert.messageText=@"Couldn’t open release notes";
        alert.informativeText=url.absoluteString;[alert beginSheetModalForWindow:self.window completionHandler:nil];
    }
}
- (NSView *)availableStatus:(NSString *)status {
    NSTextField *label=managerLabel(status,12,NSColor.secondaryLabelColor);
    label.maximumNumberOfLines=1;label.lineBreakMode=NSLineBreakByTruncatingTail;label.toolTip=status;
    return label;
}
- (BOOL)unresolvedComponent:(NSDictionary *)change {
    if(![change isKindOfClass:NSDictionary.class])return NO;
    NSString *reason=change[@"reason"];
    return [reason isKindOfClass:NSString.class] && ([reason containsString:@"unknown"] || [reason hasPrefix:@"Cannot compare"]);
}
- (BOOL)localManager {
    // The private builder deliberately skips Manager release discovery.
    id installed=self.managerCheckResult[@"manager_installed"];
    id available=self.managerCheckResult[@"manager_available"];
    return [installed isKindOfClass:NSDictionary.class] &&
        [installed[@"InkscapeMCPDistribution"] isEqual:@"local-candidate"] &&
        [self.managerCheckResult[@"manager_update_available"] isEqual:@NO] &&
        (!available || available==NSNull.null);
}
- (BOOL)manualComponent:(id)change {
    return [change isKindOfClass:NSDictionary.class] && [change[@"changes"] isEqual:@NO] &&
        [change[@"manual_update"] isEqual:@YES];
}
- (BOOL)manualConnection {
    id plan=self.componentCheck[@"plan"];
    return [plan isKindOfClass:NSDictionary.class] &&
        ([self manualComponent:plan[@"runtime"]] || [self manualComponent:plan[@"instructions"]]);
}
- (BOOL)unknownManagerVersion {
    NSDictionary *installed=self.managerCheckResult[@"manager_installed"];
    if(![self.managerCheckResult[@"manager_update_available"] isEqual:@NO] || self.localManager)return NO;
    if(![installed isKindOfClass:NSDictionary.class])return YES;
    NSString *tag=installed[@"InkscapeMCPDistribution"];
    return ![tag isKindOfClass:NSString.class] || ![self releaseNotesURL:[tag hasPrefix:@"v"] ? tag : [@"v" stringByAppendingString:tag]];
}
- (NSString *)checkProblem:(NSString *)error {
    if([error isEqual:@"no compatible update release found on the selected channel"])
        return @"No compatible release was found on this channel.";
    if([error localizedCaseInsensitiveContainsString:@"timed out"])return @"The check timed out. Try again.";
    if([error localizedCaseInsensitiveContainsString:@"could not be reached"])return @"GitHub could not be reached. Check your internet connection.";
    return @"The update check failed. Try again.";
}
- (NSView *)availableComponent:(NSString *)name {
    if(self.checkTask)return [self availableStatus:@"Checking…"];
    if(self.componentCheckError)return [self availableStatus:@"Check failed"];
    if(!self.componentCheck)return [self availableStatus:@"Not checked"];
    NSDictionary *plan=self.componentCheck[@"plan"];
    NSDictionary *change=[plan isKindOfClass:NSDictionary.class] ? plan[name] : nil;
    if(![change isKindOfClass:NSDictionary.class] || ![change[@"changes"] isKindOfClass:NSNumber.class] || [self unresolvedComponent:change])
        return [self availableStatus:@"Unknown"];
    if([self manualComponent:change])return [self availableStatus:@"Manual update"];
    if(![change[@"changes"] boolValue])return [self availableStatus:@"No update"];
    // A release can reuse an earlier Runtime. Its tag identifies the package.
    NSString *title=[self releaseNotesURL:plan[@"release"]] ? [@"In " stringByAppendingString:plan[@"release"]] : @"Update available";
    BOOL text=[name isEqual:@"instructions"];
    NSString *detail=[NSString stringWithFormat:@"%@ %@",text ? @"Content" : @"Build",[self shortIdentity:change[text ? @"to_content" : @"to"]]];
    return [self componentCell:title detail:detail monospaced:YES];
}
- (NSDictionary *)availableManager {
    if(self.managerCheckTask || self.managerCheckError || ![self.managerCheckResult[@"manager_update_available"] isEqual:@YES])return nil;
    id offer=self.managerCheckResult[@"manager_available"];
    return [offer isKindOfClass:NSDictionary.class] ? offer : nil;
}
- (NSView *)availableApplication:(BOOL)launcher {
    if(self.managerCheckTask)return [self availableStatus:@"Checking…"];
    if(self.managerCheckError)return [self availableStatus:@"Check failed"];
    if(!self.managerCheckResult)return [self availableStatus:@"Not checked"];
    if(self.localManager)return [self availableStatus:launcher ? @"With Manager" : @"Manual update"];
    if([self unknownManagerVersion])return [self availableStatus:@"Unknown"];
    if([self.managerCheckResult[@"manager_update_available"] isEqual:@NO])return [self availableStatus:@"No update"];
    NSDictionary *offer=[self availableManager];
    if(!offer)return [self availableStatus:@"Unknown"];
    NSString *title=[self releaseNotesURL:offer[@"tag"]] ? offer[@"tag"] : @"Update available";
    id build=offer[@"manager_build"];
    if(launcher){
        if(!self.installedComponents || !self.installedComponents[@"launcher_build"])return [self availableStatus:@"With setup"];
        title=@"With Manager";
        id bootstrap=offer[@"bootstrap"];
        build=[bootstrap isKindOfClass:NSDictionary.class] ? bootstrap[@"build_id"] : nil;
    }
    return [self componentCell:title detail:[NSString stringWithFormat:@"Build %@",[self shortIdentity:build]] monospaced:YES];
}
- (NSView *)installedComponentSummary {
    NSDictionary *v=self.installedComponents;NSString *empty=[self componentIdentityState];
    NSString *build=[[NSBundle mainBundle] objectForInfoDictionaryKey:@"InkscapeMCPBuildID"];
    NSString *text=[self releaseNotesURL:v[@"instructions_version"]] ? v[@"instructions_version"] : @"Installed";
    BOOL damaged=[v[@"bootstrap_damaged"] isEqual:@YES];
    NSString *launcher=damaged ? @"Needs repair" : [NSString stringWithFormat:@"Compatibility %@",[self displayValue:v[@"launcher_version"]]];
    NSArray *rows=@[
        @[@"Manager",@"Desktop application",self.localManager ? @"Local build" : [self managerVersion],[NSString stringWithFormat:@"Build %@",[self shortIdentity:build]],[self availableApplication:NO]],
        @[@"Runtime",@"MCP server",v ? [self runtimeOrigin] : empty,v ? [NSString stringWithFormat:@"Build %@",[self shortIdentity:v[@"runtime_build"]]] : @"",[self availableComponent:@"runtime"]],
        @[@"Agent instructions & skill",@"Agent guidance",v ? text : empty,v ? [NSString stringWithFormat:@"Content %@",[self shortIdentity:v[@"instructions_content"]]] : @"",[self availableComponent:@"instructions"]],
        @[@"Launcher",@"Permanent entry point",v ? launcher : empty,v && !damaged ? [NSString stringWithFormat:@"Build %@",[self shortIdentity:v[@"launcher_build"]]] : @"",[self availableApplication:YES]]
    ];
    NSMutableArray *gridRows=[NSMutableArray new];NSMutableArray<NSTextField *> *headings=[NSMutableArray new];
    for(NSString *heading in @[@"Component",@"Installed",@"Available"])[headings addObject:managerLabel(heading,12,NSColor.secondaryLabelColor)];
    [gridRows addObject:headings];
    for(NSArray *row in rows){
        [gridRows addObject:@[[self componentCell:row[0] detail:row[1] monospaced:NO],[self componentCell:row[2] detail:row[3] monospaced:YES],row[4]]];
    }
    NSGridView *grid=[NSGridView gridViewWithViews:gridRows];grid.identifier=@"component-summary";
    grid.rowSpacing=18;grid.columnSpacing=16;grid.xPlacement=NSGridCellPlacementFill;grid.yPlacement=NSGridCellPlacementCenter;
    [grid columnAtIndex:0].width=164;
    [headings[1].widthAnchor constraintEqualToAnchor:headings[2].widthAnchor].active=YES;
    return managerCard(grid);
}
- (NSView *)compactManagerLocation {
    NSString *path=[NSBundle mainBundle].bundlePath;
    NSTextField *channel=managerLabel([NSString stringWithFormat:@"%@",self.channel.titleOfSelectedItem],12,NSColor.secondaryLabelColor);
    channel.maximumNumberOfLines=1;channel.lineBreakMode=NSLineBreakByTruncatingMiddle;
    NSTextField *location=[self pathLabel:[NSString stringWithFormat:@"App: %@",path.stringByAbbreviatingWithTildeInPath]];
    location.identifier=@"compact-manager-path";location.maximumNumberOfLines=1;location.toolTip=path;location.accessibilityLabel=[NSString stringWithFormat:@"Running Manager: %@",path];
    NSStackView *text=managerStack(@[channel,location],NSUserInterfaceLayoutOrientationVertical,6);managerFill(channel,text);managerFill(location,text);
    [text setContentHuggingPriority:1 forOrientation:NSLayoutConstraintOrientationHorizontal];
    [text.widthAnchor constraintGreaterThanOrEqualToConstant:220].active=YES;
    return text;
}
- (NSView *)versionRow:(NSString *)title value:(NSString *)value {
    NSTextField *name=managerLabel(title,14,NSColor.labelColor);
    name.font=[NSFont systemFontOfSize:14 weight:NSFontWeightMedium];
    NSTextField *version=managerLabel(value,13,NSColor.secondaryLabelColor);
    version.selectable=YES;version.alignment=NSTextAlignmentRight;
    version.accessibilityLabel=[NSString stringWithFormat:@"%@ version",title];
    NSStackView *row=managerStack(@[name,managerSpacer(),version],NSUserInterfaceLayoutOrientationHorizontal,16);
    row.edgeInsets=NSEdgeInsetsMake(0,0,0,16);
    [row.heightAnchor constraintGreaterThanOrEqualToConstant:22].active=YES;
    return row;
}
- (NSView *)versionSummary {
    NSString *manager=[self managerVersion];
    if(self.localManager || [manager isEqual:@"local-candidate"] || [manager isEqual:@"development"])manager=@"Local build";
    NSString *connection=self.installedComponents[@"runtime_distribution"];
    if(!self.installedComponents)connection=[self componentIdentityState];
    else if(self.repairRequired)connection=@"Needs repair";
    else if(![self releaseNotesURL:connection])connection=[self runtimeOrigin];
    NSBox *divider=[NSBox new];divider.boxType=NSBoxSeparator;
    NSStackView *rows=managerStack(@[[self versionRow:@"Manager" value:manager],divider,[self versionRow:@"Connection" value:connection]],NSUserInterfaceLayoutOrientationVertical,15);
    for(NSView *view in rows.arrangedSubviews)managerFill(view,rows);
    NSBox *card=managerCard(rows);card.identifier=@"version-summary";
    return card;
}
- (void)toggleComponents:(id)sender {
    if(self.running || self.detailsWindow || ![self.managerPage isEqual:@"versions"])return;
    self.componentsExpanded=!self.componentsExpanded;
    [self renderManagerPage];
    [self.window makeFirstResponder:self.pageManagerAction];
    NSAccessibilityPostNotification(self.pageManagerAction,NSAccessibilityValueChangedNotification);
}
- (NSButton *)versionLink:(NSString *)title action:(SEL)action {
    NSButton *link=[self pageButton:title action:action];
    link.bordered=NO;link.contentTintColor=[self versionsActionColor:NO];
    link.font=[NSFont systemFontOfSize:13 weight:NSFontWeightMedium];
    [link.heightAnchor constraintGreaterThanOrEqualToConstant:34].active=YES;
    return link;
}
- (NSView *)versionActions {
    self.pageManagerAction=[self versionLink:self.componentsExpanded ? @"Hide components" : @"Show all components" action:@selector(toggleComponents:)];
    self.pageManagerAction.identifier=@"toggle-components";
    self.pageManagerAction.accessibilityExpanded=self.componentsExpanded;
    NSButton *details=[self versionLink:@"Build IDs & paths" action:@selector(showTechnicalDetails:)];
    NSStackView *actions=managerStack(@[self.pageManagerAction,details],NSUserInterfaceLayoutOrientationHorizontal,32);
    id plan=self.componentCheck[@"plan"];
    id components=!self.checkTask && !self.componentCheckError && [self.componentCheck[@"update_available"] isEqual:@YES]
        && [plan isKindOfClass:NSDictionary.class] ? plan[@"release"] : nil;
    NSArray *tags=@[[self availableManager][@"tag"] ?: [self managerVersion],components ?: self.installedComponents[@"runtime_distribution"] ?: @""];
    NSMutableArray *valid=[NSMutableArray new];
    for(id tag in [NSOrderedSet orderedSetWithArray:tags])if([self releaseNotesURL:tag])[valid addObject:tag];
    if(valid.count){
        NSButton *notes=[self versionLink:@"Release notes" action:@selector(openReleaseNotes:)];
        notes.identifier=@"release-notes";
        notes.toolTip=valid.count==1 ? [self releaseNotesURL:valid.firstObject].absoluteString : @"Choose a release on GitHub";
        notes.accessibilityLabel=[NSString stringWithFormat:@"Release notes for %@ on GitHub",[valid componentsJoinedByString:@" and "]];
        [notes.cell setRepresentedObject:valid.count==1 ? valid.firstObject : valid.copy];
        [actions addArrangedSubview:notes];
    }
    return actions;
}
- (NSView *)savedVersionHistory {
    BOOL expanded=self.componentsExpanded;
    NSStackView *history=managerStack(@[],NSUserInterfaceLayoutOrientationVertical,16);
    history.identifier=@"update-history";
    NSTextField *heading=managerLabel(@"Recent changes",16,NSColor.labelColor);
    heading.font=[NSFont systemFontOfSize:16 weight:NSFontWeightSemibold];
    [self addUpdateView:heading to:history];
    NSMutableArray *rows=[NSMutableArray new];
    NSDateFormatter *compact=[NSDateFormatter new];
    [compact setLocalizedDateFormatFromTemplate:@"dMMMjm"];
    for(NSDictionary *item in self.updateHistory){
        if(![item isKindOfClass:NSDictionary.class] || ![item[@"time_source"] isEqual:@"record_modified"]
           || ![@[@"Runtime",@"Instructions",@"Manager"] containsObject:item[@"component"] ?: @""]
           || ![item[@"from"] isKindOfClass:NSString.class] || ![item[@"to"] isKindOfClass:NSString.class]
           || ![item[@"when"] isKindOfClass:NSNumber.class])continue;
        NSTimeInterval when=[item[@"when"] doubleValue];
        if(!(when>=0 && when<=NSDate.date.timeIntervalSince1970))continue;
        NSDate *timestamp=[NSDate dateWithTimeIntervalSince1970:when];
        NSString *date=[NSDateFormatter localizedStringFromDate:timestamp
                                                     dateStyle:NSDateFormatterMediumStyle timeStyle:NSDateFormatterShortStyle];
        NSString *change=[NSString stringWithFormat:@"%@ → %@",item[@"from"],item[@"to"]];
        NSString *component=item[@"component"];
        if(!expanded){
            if([component isEqual:@"Runtime"])component=@"Connection";
            component=[component stringByAppendingString:[item[@"from"] isEqual:@"Not installed"] ? @" installed" : @" updated"];
        }
        NSTextField *versions=managerLabel(expanded ? change : item[@"to"],13,NSColor.labelColor);
        versions.selectable=YES;versions.toolTip=change;
        versions.lineBreakMode=NSLineBreakByWordWrapping;
        [versions setContentCompressionResistancePriority:250 forOrientation:NSLayoutConstraintOrientationHorizontal];
        BOOL sameYear=[NSCalendar.currentCalendar isDate:timestamp equalToDate:NSDate.date toUnitGranularity:NSCalendarUnitYear];
        NSTextField *time=managerLabel(!expanded && sameYear ? [compact stringFromDate:timestamp] : date,12,NSColor.secondaryLabelColor);
        time.alignment=NSTextAlignmentRight;
        time.toolTip=[NSString stringWithFormat:@"Saved record modified %@",date];time.accessibilityLabel=time.toolTip;
        [rows addObject:@[managerLabel(component,13,NSColor.labelColor),versions,time]];
        if(rows.count==(expanded ? 9 : 2))break;
    }
    if(rows.count){
        if(expanded)[self addUpdateView:managerLabel(@"Dates show when each saved record was last modified.",12,NSColor.secondaryLabelColor) to:history];
        NSGridView *grid=[NSGridView gridViewWithViews:rows];
        grid.columnSpacing=16;grid.rowSpacing=16;grid.xPlacement=NSGridCellPlacementFill;grid.yPlacement=NSGridCellPlacementCenter;
        if(!expanded)[grid columnAtIndex:0].width=216;
        [self addUpdateView:grid to:history];
    }else [self addUpdateView:managerLabel(@"No saved changes to show.",13,NSColor.secondaryLabelColor) to:history];
    return history;
}
- (NSView *)versionsAndHistory {
    NSStackView *body=managerStack(@[],NSUserInterfaceLayoutOrientationVertical,18);
    NSView *summary=[self versionSummary];
    [self addUpdateView:summary to:body];
    [body setCustomSpacing:8 afterView:summary];
    NSView *actions=[self versionActions];[body addArrangedSubview:actions];
    [body setCustomSpacing:30 afterView:actions];
    if(self.otherManagerApplication.length){
        NSString *other=self.otherManagerApplication.stringByAbbreviatingWithTildeInPath;
        NSTextField *notice=managerLabel([NSString stringWithFormat:@"Another copy is in %@. Only the running copy will be updated.",other],12,NSColor.labelColor);
        notice.identifier=@"other-manager";notice.selectable=YES;
        [self addUpdateView:notice to:body];
    }
    if(self.componentsExpanded){
        [self addUpdateView:[self installedComponentSummary] to:body];
        [self addUpdateView:[self compactManagerLocation] to:body];
    }
    id plan=self.componentCheck[@"plan"];
    NSString *managerIssue=self.managerCheckError ? [self checkProblem:self.managerCheckError] :
        [self unknownManagerVersion] ? @"The installed build has no comparable release version." : nil;
    NSString *componentIssue=self.componentCheckError ? [self checkProblem:self.componentCheckError] : nil;
    if(!componentIssue && [plan isKindOfClass:NSDictionary.class] && ([self unresolvedComponent:plan[@"runtime"]] || [self unresolvedComponent:plan[@"instructions"]]))
        componentIssue=@"The installed version could not be compared with this release.";
    if(managerIssue)[self addUpdateView:[self updateParagraph:[@"Manager — " stringByAppendingString:managerIssue]] to:body];
    else if(self.localManager && self.componentsExpanded)[self addUpdateView:[self updateParagraph:@"To update this local build of Manager, replace the app in the same folder."] to:body];
    if(componentIssue)[self addUpdateView:[self updateParagraph:[@"Connection — " stringByAppendingString:componentIssue]] to:body];
    NSView *history=[self savedVersionHistory];[self addUpdateView:history to:body];
    [body setCustomSpacing:29 afterView:history];
    self.pageSecondary=[self pageButton:@"Restore previous version…" action:@selector(rollbackFromSettings:)];
    self.pageSecondary.identifier=@"restore-previous-version";
    self.pageSecondary.controlSize=NSControlSizeLarge;
    self.pageSecondary.toolTip=@"Restore the previous connection. Client settings and skills may also change.";
    self.pageSecondary.accessibilityHelp=self.pageSecondary.toolTip;
    [self.pageSecondary.widthAnchor constraintGreaterThanOrEqualToConstant:220].active=YES;
    [body addArrangedSubview:self.pageSecondary];
    return body;
}
- (NSArray<NSDictionary<NSString *,NSString *> *> *)technicalFields {
    NSDictionary *v=self.installedComponents;NSBundle *bundle=NSBundle.mainBundle;
    NSString *manager=[NSString stringWithFormat:@"Build %@ · %@\nSource %@",[self displayValue:[bundle objectForInfoDictionaryKey:@"InkscapeMCPBuildID"]],[self managerVersion],[self displayValue:[bundle objectForInfoDictionaryKey:@"InkscapeMCPRevision"]]];
    NSString *runtime=v ? [NSString stringWithFormat:@"Build %@ · %@\nSource %@",[self displayValue:v[@"runtime_build"]],[self runtimeOrigin],[self displayValue:v[@"runtime_revision"]]] : [self componentIdentityState];
    NSString *instructions=v ? [NSString stringWithFormat:@"Content %@\nVersion %@",[self displayValue:v[@"instructions_content"]],[self displayValue:v[@"instructions_version"]]] : [self componentIdentityState];
    NSString *launcher=v ? [NSString stringWithFormat:@"Build %@ · compatibility %@\nSource %@",[self displayValue:v[@"launcher_build"]],[self displayValue:v[@"launcher_version"]],[self displayValue:v[@"launcher_revision"]]] : [self componentIdentityState];
    NSDictionary *signature=[v[@"manager_helper_signing"] isKindOfClass:NSDictionary.class] ? v[@"manager_helper_signing"] : nil;
    NSString *signing=[signature[@"status"] isEqual:@"developer_id_verified"] ? [NSString stringWithFormat:@"Developer ID verified (%@)",[self displayValue:signature[@"team_id"]]] : [signature[@"status"] isEqual:@"ad_hoc"] ? @"Development (ad-hoc)" : @"Not verified";
    return @[
        @{@"label":@"Running Manager",@"value":manager},
        @{@"label":@"Runtime",@"value":runtime},
        @{@"label":@"Agent instructions & skill",@"value":instructions},
        @{@"label":@"Launcher",@"value":launcher},
        @{@"label":@"Running Manager · full path",@"value":bundle.bundlePath},
        @{@"label":@"MCP installation · full path",@"value":[self displayValue:self.installation]},
        @{@"label":@"Inkscape · executable path",@"value":self.inkscape ?: @"Not found"},
        @{@"label":@"Bundled helper signing",@"value":signing},
        @{@"label":@"Notarization on this Mac",@"value":@"Not checked"}
    ];
}
- (NSPasteboard *)technicalPasteboard {return NSPasteboard.generalPasteboard;}
- (void)copyTechnicalValue:(ManagerCopyButton *)button {
    NSPasteboard *pasteboard=[self technicalPasteboard];[pasteboard clearContents];
    BOOL copied=[pasteboard setString:button.clipboardValue forType:NSPasteboardTypeString];
    button.title=copied ? @"Copied ✓" : @"Copy failed";NSUInteger generation=++button.feedbackGeneration;
    NSAccessibilityPostNotificationWithUserInfo(NSApp,NSAccessibilityAnnouncementRequestedNotification,@{NSAccessibilityAnnouncementKey:copied ? @"Copied" : @"Copy failed",NSAccessibilityPriorityKey:@(NSAccessibilityPriorityMedium)});
    __weak ManagerCopyButton *weakButton=button;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW,2*NSEC_PER_SEC),dispatch_get_main_queue(),^{
        ManagerCopyButton *current=weakButton;if(current && current.feedbackGeneration==generation)current.title=current.normalTitle;
    });
}
- (ManagerCopyButton *)technicalCopyButton:(NSString *)title value:(NSString *)value label:(NSString *)label {
    ManagerCopyButton *button=[ManagerCopyButton buttonWithTitle:title target:self action:@selector(copyTechnicalValue:)];
    button.bezelStyle=NSBezelStyleRounded;button.clipboardValue=value;button.normalTitle=title;
    button.accessibilityLabel=[NSString stringWithFormat:@"%@ — %@",title,label];
    [button.widthAnchor constraintGreaterThanOrEqualToConstant:MAX(96,button.intrinsicContentSize.width)].active=YES;
    [button setContentCompressionResistancePriority:NSLayoutPriorityRequired forOrientation:NSLayoutConstraintOrientationHorizontal];return button;
}
- (void)showTechnicalDetails:(id)sender {
    if(self.running || self.managerReview || self.detailsWindow)return;
    NSArray *fields=[self technicalFields];
    NSWindow *sheet=[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,700,744) styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskResizable backing:NSBackingStoreBuffered defer:NO];
    sheet.title=@"Build IDs & paths";sheet.contentMinSize=NSMakeSize(480,400);self.detailsWindow=sheet;
    NSTextField *heading=managerLabel(sheet.title,22,NSColor.labelColor);heading.font=[NSFont systemFontOfSize:22 weight:NSFontWeightSemibold];
    NSTextField *guidance=managerLabel(@"Full values are shown below. Copy keeps the complete value.",12,NSColor.secondaryLabelColor);
    NSStackView *header=managerStack(@[heading,guidance],NSUserInterfaceLayoutOrientationVertical,8);managerFill(guidance,header);
    header.translatesAutoresizingMaskIntoConstraints=NO;[sheet.contentView addSubview:header];
    NSScrollView *scroll=[NSScrollView new];scroll.drawsBackground=NO;scroll.hasVerticalScroller=YES;scroll.autohidesScrollers=YES;scroll.translatesAutoresizingMaskIntoConstraints=NO;[sheet.contentView addSubview:scroll];
    NSView *document=[ManagerDocumentView new];document.translatesAutoresizingMaskIntoConstraints=NO;scroll.documentView=document;
    NSStackView *body=managerStack(@[],NSUserInterfaceLayoutOrientationVertical,16);body.translatesAutoresizingMaskIntoConstraints=NO;[document addSubview:body];
    NSMutableArray *all=[NSMutableArray new];
    for(NSDictionary *field in fields){
        NSString *label=field[@"label"],*value=field[@"value"];[all addObject:[NSString stringWithFormat:@"%@\n%@",label,value]];
        NSTextField *name=managerLabel(label,12,NSColor.secondaryLabelColor);
        NSTextField *text=managerLabel(value,12,NSColor.labelColor);text.font=[NSFont monospacedSystemFontOfSize:12 weight:NSFontWeightRegular];
        text.selectable=YES;text.maximumNumberOfLines=0;text.lineBreakMode=value.isAbsolutePath ? NSLineBreakByWordWrapping : NSLineBreakByCharWrapping;text.identifier=@"technical-value";text.accessibilityLabel=label;
        [text setContentCompressionResistancePriority:250 forOrientation:NSLayoutConstraintOrientationHorizontal];
        ManagerCopyButton *copy=[self technicalCopyButton:@"Copy" value:value label:label];
        NSStackView *row=managerStack(@[text,managerSpacer(),copy],NSUserInterfaceLayoutOrientationHorizontal,16);row.alignment=NSLayoutAttributeTop;
        NSStackView *section=managerStack(@[name,row],NSUserInterfaceLayoutOrientationVertical,8);managerFill(row,section);
        [self addUpdateView:section to:body];
        NSBox *separator=[NSBox new];separator.boxType=NSBoxSeparator;[self addUpdateView:separator to:body];
    }
    ManagerCopyButton *copyAll=[self technicalCopyButton:@"Copy all details" value:[all componentsJoinedByString:@"\n\n"] label:@"Build IDs & paths"];
    NSButton *done=[self pageButton:@"Done" action:@selector(closeExactChanges:)];done.keyEquivalent=@"\033";[self stylePrimary:done];
    NSStackView *footer=managerStack(@[copyAll,managerSpacer(),done],NSUserInterfaceLayoutOrientationHorizontal,16);footer.translatesAutoresizingMaskIntoConstraints=NO;[sheet.contentView addSubview:footer];
    [NSLayoutConstraint activateConstraints:@[
        [header.leadingAnchor constraintEqualToAnchor:sheet.contentView.leadingAnchor constant:28],[header.trailingAnchor constraintEqualToAnchor:sheet.contentView.trailingAnchor constant:-28],[header.topAnchor constraintEqualToAnchor:sheet.contentView.topAnchor constant:24],
        [scroll.leadingAnchor constraintEqualToAnchor:sheet.contentView.leadingAnchor constant:28],[scroll.trailingAnchor constraintEqualToAnchor:sheet.contentView.trailingAnchor constant:-28],[scroll.topAnchor constraintEqualToAnchor:header.bottomAnchor constant:20],[scroll.bottomAnchor constraintEqualToAnchor:footer.topAnchor constant:-20],
        [document.widthAnchor constraintEqualToAnchor:scroll.contentView.widthAnchor],[body.leadingAnchor constraintEqualToAnchor:document.leadingAnchor],[body.trailingAnchor constraintEqualToAnchor:document.trailingAnchor],[body.topAnchor constraintEqualToAnchor:document.topAnchor],[body.bottomAnchor constraintEqualToAnchor:document.bottomAnchor],
        [footer.leadingAnchor constraintEqualToAnchor:sheet.contentView.leadingAnchor constant:28],[footer.trailingAnchor constraintEqualToAnchor:sheet.contentView.trailingAnchor constant:-28],[footer.bottomAnchor constraintEqualToAnchor:sheet.contentView.bottomAnchor constant:-24]
    ]];
    [self.window beginSheet:sheet completionHandler:nil];
}
