# C# Test Inventory

One row is listed for each xUnit `[Fact]` or `[Theory]` method in `CloudFolderBrowser.Tests/*.cs`; theory data cases are represented by their single test method. Assertion summaries state the behavior the method checks. Rust destinations use the crate/module areas named in `AGENTS.md`.

| C# test method | What it asserts | Rust target |
|---|---|---|
| **AccountAndProviderTests.cs** |  |  |
| `AccountStore_EncryptsSecretsAndSwitchesActiveProfile` | Verifies that account store encrypts secrets and switches active profile. | `cfb-core::accounts` |
| `AccountStore_RemovingActiveProfilePromotesNewestReplacement` | Verifies that account store removing active profile promotes newest replacement. | `cfb-core::accounts` |
| `AccountStore_PreservesCorruptFileBeforeNextWrite` | Verifies that account store preserves corrupt file before next write. | `cfb-core::accounts` |
| `DropboxProvider_NormalizesPublicLinks` | Verifies that dropbox provider normalizes public links. | `cfb-core::providers` |
| `GoogleDriveProvider_NormalizesPublicFileLinks` | Verifies that google drive provider normalizes public file links. | `cfb-core::providers` |
| `GoogleDriveProvider_RejectsPublicFolderWithoutOauth` | Verifies that google drive provider rejects public folder without oauth. | `cfb-core::providers` |
| `Registry_RecognizesNewPublicProviders` | Verifies that registry recognizes new public providers. | `cfb-core::providers` |
| `TeraBoxProvider_PreservesShareForDebridRouting` | Verifies that tera box provider preserves share for debrid routing. | `cfb-core::providers` |
| **AllsyncAuthenticationServiceTests.cs** |  |  |
| `RejectedSavedPassword_IsChallengedAndRetriedOutsideTheUi` | Verifies that rejected saved password is challenged and retried outside the ui. | `cfb-core::providers` |
| `RepeatedUnauthorizedResponses_RequestAnotherCredential` | Verifies that repeated unauthorized responses request another credential. | `cfb-core::providers` |
| `CancelledCredentialChallenge_StopsWithoutAnotherRequest` | Verifies that cancelled credential challenge stops without another request. | `cfb-core::providers` |
| `ProviderStatus_IsMappedWithoutAWinFormsDependency` | Verifies that provider status is mapped without a win forms dependency. | `cfb-core::providers` |
| **AllsyncPortableProviderTests.cs** |  |  |
| `PortableProvider_ChallengesForPasswordAndBuildsTreeWithoutMainForm` | Verifies that portable provider challenges for password and builds tree without main form. | `cfb-core::providers` |
| `PortableProvider_PreservesPathsAndUnknownSize` | Verifies that portable provider preserves paths and unknown size. | `cfb-core::providers` |
| `LegacyPreload_DoesNotDecodeQueryPathTwice` | Verifies that legacy preload does not decode query path twice. | `cfb-core::providers` |
| **BugRegressionTests.cs** |  |  |
| `MegaFileLink_IsCanonicalForSingleFilesAndFolderChildren` | Verifies that mega file link is canonical for single files and folder children. | `mega-client` |
| `ThemeApply_PreservesExplicitTypography` | Verifies that theme apply preserves explicit typography. | `rust/app` |
| `TreeViewAdv_RendersNodesUsingItsForegroundColor` | Verifies that tree view adv renders nodes using its foreground color. | `rust/app` |
| `ThemedProgressBar_RendersSmallValuesProportionally` | Verifies that themed progress bar renders small values proportionally. | `rust/app` |
| `QloudProvider_DoesNotMatchPartialHostLabel` | Verifies that qloud provider does not match partial host label. | `cfb-core::providers` |
| `DownloadLogUri_RedactsPathQueryAndFragment` | Verifies that download log uri redacts path query and fragment. | `cfb-core::download` |
| `CookiePath_DoesNotMatchSiblingPrefix` | Verifies that cookie path does not match sibling prefix. | `cfb-core::net` |
| `DownloadHistory_PreservesCorruptFileAndSupportsBatchUpsert` | Verifies that download history preserves corrupt file and supports batch upsert. | `cfb-core::download` |
| `ChecksumManifest_FindReturnsAnIndependentSnapshot` | Verifies that checksum manifest find returns an independent snapshot. | `cfb-core::net` |
| `ParsePath_ReturnsEmptyCollectionWhenNoSegmentMatches` | Verifies that parse path returns empty collection when no segment matches. | `cfb-core::download` |
| `YandexLastUploadedList_ReadOnlyIListSupportsIndexing` | Verifies that yandex last uploaded list read only i list supports indexing. | `yandex-disk` |
| `FolderSorter_UsesExpectedAscendingOrderAndToleratesBadDates` | Verifies that folder sorter uses expected ascending order and tolerates bad dates. | `cfb-core::sync` |
| `CircularProgressIndicator_RendersAndDisposesWithoutLegacyPackage` | Verifies that circular progress indicator renders and disposes without legacy package. | `rust/app` |
| `SyncSettingsDownloadCard_ContainsEveryDownloadOption` | Verifies that sync settings download card contains every download option. | `rust/app` |
| **ComprehensiveAuditTests.cs** |  |  |
| `LocalFolder_CountsFilesAcrossTheTree` | Verifies that local folder counts files across the tree. | `cfb-core::sync` |
| `ChecksumManifest_RecordReturnsIndependentSnapshot` | Verifies that checksum manifest record returns independent snapshot. | `cfb-core::net` |
| `SyncPlan_PreservesDistinctCaseSensitiveRemoteNames` | Verifies that sync plan preserves distinct case sensitive remote names. | `cfb-core::sync` |
| `Persistence_IgnoresNullEntriesInOtherwiseValidJson` | Verifies that null JSON entries are ignored when loading download history, checksum manifests, and accounts. | `cfb-core::{accounts,download,net}` |
| `DnsEndpoint_RejectsComponentsThatWouldBeSilentlyIgnored` | Verifies that dns endpoint rejects components that would be silently ignored. | `cfb-core::net` |
| `SegmentedFailure_CancelsOtherWorkersImmediately` | Verifies that segmented failure cancels other workers immediately. | `cfb-core::download` |
| `SyncPreview_CollisionPathUsesSameSanitizationAsDownloader` | Verifies that sync preview collision path uses same sanitization as downloader. | `cfb-core::sync` |
| **DebridResolverTests.cs** |  |  |
| `ResolveAsync_ParsesOfficialProviderResponse` | Verifies that resolve async parses official provider response. | `cfb-core::net` |
| `TorBox_TeraBoxShareRequestsZipAndReturnsPreparedLink` | Verifies that tor box tera box share requests zip and returns prepared link. | `cfb-core::net` |
| `TorBox_TeraBoxShareReportsTemporarilyUnavailableHost` | Verifies that tor box tera box share reports temporarily unavailable host. | `cfb-core::net` |
| `ResolveAsync_DoesNotAcceptProviderErrorAsDownloadLink` | Verifies that resolve async does not accept provider error as download link. | `cfb-core::net` |
| `AutomaticRoute_UsesDirectThenFallsBackToDebridAfterAccessFailure` | Verifies that automatic route uses direct then falls back to debrid after access failure. | `cfb-core::net` |
| `AutomaticRoute_RequiredLinkSkipsDirectAndContinuesAfterProviderFailure` | Verifies that automatic route required link skips direct and continues after provider failure. | `cfb-core::net` |
| `AutomaticRoute_CoolsDownFailingProviderForOtherFilesOnSameHost` | Verifies that automatic route cools down failing provider for other files on same host. | `cfb-core::net` |
| `AutomaticRouteScoring_PrefersPreviouslySuccessfulProviderAfterCooldown` | Verifies that automatic route scoring prefers previously successful provider after cooldown. | `cfb-core::net` |
| **DnsCacheAuditTests.cs** |  |  |
| `UdpResolver_DoesNotUseAddressesPastTheirTtl` | Verifies that udp resolver does not use addresses past their ttl. | `cfb-core::net` |
| `UdpResolver_ReusesAnUnexpiredAnswer` | Verifies that udp resolver reuses an unexpired answer. | `cfb-core::net` |
| `SecureResolver_ZeroTtlIsNotCached` | Verifies that secure resolver zero ttl is not cached. | `cfb-core::net` |
| `SecureResolver_OneTruncatedConnectionDoesNotDiscardOtherAddressFamily` | Verifies that secure resolver one truncated connection does not discard other address family. | `cfb-core::net` |
| `SecureResolver_ExternalCancellationIsPropagated` | Verifies that secure resolver external cancellation is propagated. | `cfb-core::net` |
| **EighthPassAuditTests.cs** |  |  |
| `Retry_RejectsInvalidSavePaths` | Verifies that retry rejects invalid save paths. | `cfb-core::download` |
| `Retry_RejectsNegativeExpectedSize` | Verifies that retry rejects negative expected size. | `cfb-core::download` |
| `Retry_RejectsMalformedSourceBeforeCredentialLookup` | Verifies that retry rejects malformed source before credential lookup. | `cfb-core::download` |
| `Retry_PreservesValidAbsoluteDestination` | Verifies that retry preserves valid absolute destination. | `cfb-core::download` |
| `WebIndex_RejectsAmbiguousEscapedTraversal` | Verifies that web index rejects ambiguous escaped traversal. | `cfb-core::providers` |
| `WebIndex_AllowsOrdinaryEscapedFileName` | Verifies that web index allows ordinary escaped file name. | `cfb-core::providers` |
| `H5Ai_SkipsMalformedLinkAndKeepsValidFiles` | Verifies that h5 ai skips malformed link and keeps valid files. | `cfb-core::providers` |
| `ProviderRegistry_ContinuesAfterBrokenPluginMatcher` | Verifies that provider registry continues after broken plugin matcher. | `cfb-core::providers` |
| **FifthPassAuditTests.cs** |  |  |
| `NodeCopy_PreservesSizePathAndSelectionMetadata` | Verifies that node copy preserves size path and selection metadata. | `cfb-core::download` |
| `SizeSort_UsesBytesInsteadOfRoundedDisplay` | Verifies that size sort uses bytes instead of rounded display. | `cfb-core::sync` |
| `DateSort_PreservesTimeOfDay` | Verifies that date sort preserves time of day. | `cfb-core::sync` |
| `LocalFolderSort_PutsFoldersBeforeFiles` | Verifies that local folder sort puts folders before files. | `cfb-core::sync` |
| `CookieSession_IgnoresNullEntries` | Verifies that cookie session ignores null entries. | `cfb-core::net` |
| `CookieSession_DoesNotTreatMissingDomainAsEveryHost` | Verifies that cookie session does not treat missing domain as every host. | `cfb-core::net` |
| `CookieSession_IgnoresInvalidHeaderComponents` | Verifies that cookie session ignores invalid header components. | `cfb-core::net` |
| `JdExport_PreservesEncodedUrl` | Verifies that jd export preserves encoded url. | `cfb-core::export` |
| `JdExport_UnknownSizeIsNotReportedAsEmpty` | Verifies that jd export unknown size is not reported as empty. | `cfb-core::export` |
| `HistoryRetry_DoesNotShareCredentialsAcrossShareBoundaries` | Verifies that history retry does not share credentials across share boundaries. | `cfb-core::accounts` |
| `HistoryRetry_StillGroupsFilesFromTheSameShare` | Verifies that history retry still groups files from the same share. | `cfb-core::download` |
| `CookieSession_PreservesValidEmptyValueWithDomainPathAndSecureRules` | Verifies that cookie session preserves valid empty value with domain path and secure rules. | `cfb-core::net` |
| **FolderTests.cs** |  |  |
| `CalculateFolderSize_IsIdempotent` | Verifies that calculate folder size is idempotent. | `cfb-core::sync` |
| `SaveToJson_RejectsFolderWithoutSourceUrl` | Verifies that save to json rejects folder without source url. | `cfb-core::sync` |
| `YandexResourceConversion_PreservesFileSize` | Verifies that yandex resource conversion preserves file size. | `yandex-disk` |
| **FourthPassAuditTests.cs** |  |  |
| `DefaultCloudFolder_CanBeEnumeratedAndPopulated` | Verifies that default cloud folder can be enumerated and populated. | `cfb-core::download` |
| `SyncPlan_PreservesRemotePathsBeforeLocalCollisionReview` | Verifies that sync plan preserves remote paths before local collision review. | `cfb-core::sync` |
| `FogLink_PreservesFileModificationTimestamp` | Verifies that fog link preserves file modification timestamp. | `cfb-core::export` |
| `FogLink_MissingSizeRemainsUnknown` | Verifies that fog link missing size remains unknown. | `cfb-core::export` |
| `FlatFogLink_LoadsChildrenRegardlessOfResponseOrder` | Verifies that flat fog link loads children regardless of response order. | `cfb-core::export` |
| `NetworkConfiguration_RejectsUndefinedModes` | Verifies that network configuration rejects undefined modes. | `cfb-core::net` |
| `History_PersistsUnknownSizeAndResolverRequirement` | Verifies that history persists unknown size and resolver requirement. | `cfb-core::net` |
| `History_MigratesLegacySizeMetadata` | Verifies that history migrates legacy size metadata. | `cfb-core::download` |
| `History_PreservesKnownEmptyFiles` | Verifies that history preserves known empty files. | `cfb-core::download` |
| `FlatFogLink_RejectsInvalidTreeWithoutReplacingLoadedFolder` | Verifies that flat fog link rejects invalid tree without replacing loaded folder. | `cfb-core::export` |
| `TreeFogLink_DoesNotDoubleCountReportedFolderSizes` | Verifies that tree fog link does not double count reported folder sizes. | `cfb-core::export` |
| `TreeFogLink_PreservesRemoteFolderPath` | Verifies that tree fog link preserves remote folder path. | `cfb-core::export` |
| **JDownloaderExportAuditTests.cs** |  |  |
| `Export_DoesNotRemoveAnExistingLinksDirectory` | Verifies that export does not remove an existing links directory. | `cfb-core::export` |
| `Export_SanitizesOutputFolderAndStaysWithinExportRoot` | Verifies that export sanitizes output folder and stays within export root. | `cfb-core::export` |
| `Export_FailureDoesNotLeavePartialArchiveOrChangeExistingData` | Verifies that export failure does not leave partial archive or change existing data. | `cfb-core::export` |
| `Export_WritesKnownEmptySizeAndEncodedUrlIntoZipEntry` | Verifies that export writes known empty size and encoded url into zip entry. | `cfb-core::export` |
| `Export_SeparateRunsKeepBothArchives` | Verifies that export separate runs keep both archives. | `cfb-core::export` |
| **MegaNodeRegressionTests.cs** |  |  |
| `FolderLink_ParsesSelectedNodeWithoutReadingFromTheNetwork` | Verifies that folder link parses selected node without reading from the network. | `mega-client` |
| `FileLink_ParsesFileKeyWithoutReadingFromTheNetwork` | Verifies that file link parses file key without reading from the network. | `mega-client` |
| `WrongAttributeKey_ThrowsInsteadOfCreatingAnErrorNamedFile` | Verifies that wrong attribute key throws instead of creating an error named file. | `mega-client` |
| `NodeWithMultipleEncryptedKeys_UsesEntryMatchingPublicShareKey` | Verifies that node with multiple encrypted keys uses entry matching public share key. | `mega-client` |
| `ShareRootWithMultipleKeys_UsesSelectedKeyHandle` | Verifies that share root with multiple keys uses selected key handle. | `mega-client` |
| `SharedRootKey_IsAvailableToFollowingChildrenWhenResponseHasNoKeyList` | Verifies that shared root key is available to following children when response has no key list. | `mega-client` |
| **NetworkingTests.cs** |  |  |
| `RemoteChecksum_RecognizesContentMd5` | Verifies that remote checksum recognizes content md5. | `cfb-core::net` |
| `RemoteChecksum_RejectsMismatchedFile` | Verifies that remote checksum rejects mismatched file. | `cfb-core::net` |
| `DnsServerEndpoint_ParsesAddressAndOptionalPort` | Verifies that dns server endpoint parses address and optional port. | `cfb-core::net` |
| `DnsServerEndpoint_RejectsUnsafeOrInvalidValues` | Verifies that dns server endpoint rejects unsafe or invalid values. | `cfb-core::net` |
| `NetworkConfiguration_NormalizesSupportedProxyUrls` | Verifies that network configuration normalizes supported proxy urls. | `cfb-core::net` |
| `NetworkConfiguration_RejectsUnsupportedProxyScheme` | Verifies that network configuration rejects unsupported proxy scheme. | `cfb-core::net` |
| `NetworkConfiguration_RejectsProxySecretsOrPathsInUrl` | Verifies that network configuration rejects proxy secrets or paths in url. | `cfb-core::net` |
| `ProxySecretProtector_RoundTripsWithoutPersistingPlaintext` | Verifies that proxy secret protector round trips without persisting plaintext. | `cfb-core::net` |
| `DnsResponseParser_ReadsARecordAndTtl` | Verifies that dns response parser reads a record and ttl. | `cfb-core::net` |
| `DnsResponseParser_RejectsMismatchedTransaction` | Verifies that dns response parser rejects mismatched transaction. | `cfb-core::net` |
| `SecureDnsEndpoint_MapsDohPresets` | Verifies that secure dns endpoint maps doh presets. | `cfb-core::net` |
| `SecureDnsEndpoint_ValidatesCustomDohAndDot` | Verifies that secure dns endpoint validates custom doh and dot. | `cfb-core::net` |
| `BandwidthLimiter_UnlimitedModeDoesNotDelay` | Verifies that bandwidth limiter unlimited mode does not delay. | `cfb-core::net` |
| `SettingsBackupEncryption_RoundTripsAndHidesSecrets` | Verifies that settings backup encryption round trips and hides secrets. | `cfb-core::settings` |
| `SettingsBackupEncryption_RejectsWrongPasswordAndTampering` | Verifies that settings backup encryption rejects wrong password and tampering. | `cfb-core::settings` |
| `NetworkDiagnosticsReport_DoesNotExposeProxyCredentials` | Verifies that network diagnostics report does not expose proxy credentials. | `cfb-core::net` |
| `ProviderHealth_ClassifiesTransportHealth` | Verifies that provider health classifies transport health. | `cfb-core::net` |
| `ProviderHealthTargets_AddConfiguredServicesWithoutLeakingUrlCredentials` | Verifies that provider health targets add configured services without leaking url credentials. | `cfb-core::net` |
| **NinthPassAuditTests.cs** |  |  |
| `Dns_RejectsResponseWithWrongQuestionType` | Verifies that dns rejects response with wrong question type. | `cfb-core::net` |
| `Dns_RejectsResponseWithWrongQuestionClass` | Verifies that dns rejects response with wrong question class. | `cfb-core::net` |
| `Dns_RejectsResponseWithUnexpectedQuestionCount` | Verifies that dns rejects response with unexpected question count. | `cfb-core::net` |
| `Dns_RejectsNonstandardResponseOpcode` | Verifies that dns rejects nonstandard response opcode. | `cfb-core::net` |
| `Dns_RejectsInvalidAnswerCompressionPointer` | Verifies that dns rejects invalid answer compression pointer. | `cfb-core::net` |
| `Dns_PreservesMatchingStandardResponse` | Verifies that dns preserves matching standard response. | `cfb-core::net` |
| `Dns_RejectsResponseForAnotherHost` | Verifies that dns rejects response for another host. | `cfb-core::net` |
| `Dns_IgnoresAddressForUnrelatedAnswerOwner` | Verifies that dns ignores address for unrelated answer owner. | `cfb-core::net` |
| `Dns_AcceptsCnameChainAndUsesShortestTtl` | Verifies that dns accepts cname chain and uses shortest ttl. | `cfb-core::net` |
| `FlareSolverr_RejectsNonHttpTargetBeforeRequest` | Verifies that flare solverr rejects non http target before request. | `cfb-core::net` |
| `FlareSolverr_DoesNotEmitCookiesForOtherSchemes` | Verifies that flare solverr does not emit cookies for other schemes. | `cfb-core::net` |
| `FlareSolverr_DoesNotEmitCookiesForRelativeUri` | Verifies that flare solverr does not emit cookies for relative uri. | `cfb-core::net` |
| **OctoberAuditTests.cs** |  |  |
| `Allsync_DefaultPasswordLoaderReadsEncryptedCache` | Verifies that allsync default password loader reads encrypted cache. | `cfb-core::providers` |
| `Allsync_UsesOnlyCredentialsScopedToSource` | Verifies that allsync uses only credentials scoped to source. | `cfb-core::accounts` |
| `Allsync_AcceptsAbsoluteSameOriginDavHrefs` | Verifies that allsync accepts absolute same origin dav hrefs. | `cfb-core::providers` |
| `WebIndex_OnlyByteCountsAreExact` | Verifies that web index only byte counts are exact. | `cfb-core::providers` |
| `PublicMetadata_PreservesLiteralPercentNames` | Verifies that public metadata preserves literal percent names. | `cfb-core::providers` |
| `Providers_RelativeUrisAreRejectedWithoutThrowing` | Verifies that providers relative uris are rejected without throwing. | `cfb-core::providers` |
| `SavedCache_RejectsInvalidTreeMetadata` | Verifies that saved cache rejects invalid tree metadata. | `cfb-core::providers` |
| `Allsync_EmptyShareLoadsAnEmptyRoot` | Verifies that allsync empty share loads an empty root. | `cfb-core::providers` |
| `Allsync_ReturnsAuthenticatedDownloadContextWithoutSerializingSecrets` | Verifies that allsync returns authenticated download context without serializing secrets. | `cfb-core::providers` |
| `SearchCallback_AfterDisposalDoesNotThrowOrRaiseEvents` | Verifies that search callback after disposal does not throw or raise events. | `rust/app` |
| `SearchCallback_QueuedOldChangeDoesNotCompleteNewSearchPrematurely` | Verifies that search callback queued old change does not complete new search prematurely. | `rust/app` |
| `WebIndex_ExactLargeByteCountsDoNotLosePrecision` | Verifies that web index exact large byte counts do not lose precision. | `cfb-core::providers` |
| `PortableProviderContext_ReplacesStaleCredentialsAndRemembersNewShare` | Verifies that portable provider context replaces stale credentials and remembers new share. | `cfb-core::accounts` |
| `SavedCache_DoesNotInheritPreviousShareCredentials` | Verifies that saved cache does not inherit previous share credentials. | `cfb-core::sync` |
| `Allsync_PreservesCaseSensitiveFolderIdentity` | Verifies that allsync preserves case sensitive folder identity. | `cfb-core::providers` |
| `DownloadTargets_RejectDirectoryJunctionsBeforeWriting` | Verifies that download targets reject directory junctions before writing. | `cfb-core::download` |
| `DownloadTargets_RejectUnsafeExplicitWindowsTargets` | Verifies that download targets reject unsafe explicit windows targets. | `cfb-core::download` |
| **PersistenceTests.cs** |  |  |
| `ChecksumManifest_DetectsSameLengthCorruption` | Verifies that checksum manifest detects same length corruption. | `cfb-core::net` |
| `DownloadHistory_ConvertsInterruptedJobToPausedOnReload` | Verifies that download history converts interrupted job to paused on reload. | `cfb-core::download` |
| `DownloadHistory_EncryptsSourceUrlAndRestoresItForResume` | Verifies that download history encrypts source url and restores it for resume. | `cfb-core::download` |
| `DownloadHistory_PreservesRequestedAndEffectiveRoutes` | Verifies that download history preserves requested and effective routes. | `cfb-core::download` |
| `DownloadHistory_MigratesLegacyPlaintextSourceUrl` | Verifies that download history migrates legacy plaintext source url. | `cfb-core::download` |
| `FileDownload_HistoryWriteFailureDoesNotAbortTransferState` | Verifies that file download history write failure does not abort transfer state. | `cfb-core::download` |
| **ProviderRegistryTests.cs** |  |  |
| `Resolve_RecognizesBuiltInProviders` | Verifies that resolve recognizes built in providers. | `cfb-core::providers` |
| `Resolve_UnsupportedSchemeReturnsNull` | Verifies that resolve unsupported scheme returns null. | `cfb-core::providers` |
| `LoadAsync_RunsPortableV2ProviderThroughRegistry` | Verifies that load async runs portable v2 provider through registry. | `cfb-core::providers` |
| `LoadAsync_KeepsV1ProvidersCompatible` | Verifies that load async keeps v1 providers compatible. | `cfb-core::providers` |
| `LoadPortableAsync_RejectsHostIntegratedProviderClearly` | Verifies that load portable async rejects host integrated provider clearly. | `cfb-core::providers` |
| `Register_RejectsUnsupportedContractVersion` | Verifies that register rejects unsupported contract version. | `cfb-core::providers` |
| `BuiltIns_ExposeUniqueV2HealthAndResolverMetadata` | Verifies that built ins expose unique v2 health and resolver metadata. | `cfb-core::providers` |
| `BuiltIns_DeclareTheirExecutionBoundary` | Verifies that built ins declare their execution boundary. | `cfb-core::providers` |
| `H5AiProvider_ParsesNestedIndexWithoutMainForm` | Verifies that h5 ai provider parses nested index without main form. | `cfb-core::providers` |
| `WebIndexSizeParser_HandlesDecimalAndBinaryUnits` | Verifies that web index size parser handles decimal and binary units. | `cfb-core::providers` |
| **RealDownloadIntegrationTests.cs** |  |  |
| `DirectDownload_WritesExactBytesHistoryAndChecksum` | Verifies that direct download writes exact bytes history and checksum. | `cfb-core::download` |
| `HistoryRetry_UnknownSizePreservesPartialBytesAndLearnsRemoteSize` | Verifies that history retry unknown size preserves partial bytes and learns remote size. | `cfb-core::download` |
| `HistoryRetry_ResolverRequiredDoesNotRequestSharePageAsAFile` | Verifies that history retry resolver required does not request share page as a file. | `cfb-core::net` |
| `LargeFile_UsesValidatedConcurrentSegmentsAndAssemblesExactBytes` | Verifies that large file uses validated concurrent segments and assembles exact bytes. | `cfb-core::download` |
| `RangeIgnoringServer_FallsBackToSingleStreamWithoutCorruption` | Verifies that range ignoring server falls back to single stream without corruption. | `cfb-core::download` |
| `SegmentedToggleOff_UsesSingleStreamForLargeFile` | Verifies that segmented toggle off uses single stream for large file. | `cfb-core::download` |
| `PersistentByteMap_ResumesAfterWorkerLimitChanges` | Verifies that persistent byte map resumes after worker limit changes. | `cfb-core::download` |
| `RemoteChecksumToggle_RejectsMismatchedProviderHash` | Verifies that remote checksum toggle rejects mismatched provider hash. | `cfb-core::net` |
| `SmartScheduler_RespectsPerHostLimit` | Verifies that smart scheduler respects per host limit. | `cfb-core::download` |
| `ArchiveToggle_ExtractsZipWithoutDeletingArchive` | Verifies that archive toggle extracts zip without deleting archive. | `cfb-core::download` |
| `BrokenSegment_RetryResumesSidecarsInsteadOfRestartingFile` | Verifies that broken segment retry resumes sidecars instead of restarting file. | `cfb-core::download` |
| `ExistingPart_ResumesWithHttpRangeAndKeepsExactContent` | Verifies that existing part resumes with http range and keeps exact content. | `cfb-core::download` |
| `ServerIgnoringRange_RestartsPartialFileWithoutDuplicatingBytes` | Verifies that server ignoring range restarts partial file without duplicating bytes. | `cfb-core::download` |
| `UnknownSizePartAlreadyComplete_AcceptsRangeNotSatisfiableTotal` | Verifies that unknown size part already complete accepts range not satisfiable total. | `cfb-core::download` |
| `BrokenConnection_RetriesUsingBytesAlreadyWritten` | Verifies that broken connection retries using bytes already written. | `cfb-core::download` |
| `UnknownLengthChunkedResponse_CompletesWithoutFalseSizeFailure` | Verifies that unknown length chunked response completes without false size failure. | `cfb-core::download` |
| `HtmlMasqueradingAsFile_IsRejectedWithoutCreatingFinalFile` | Verifies that html masquerading as file is rejected without creating final file. | `cfb-core::download` |
| `NoContentResponse_IsRejectedInsteadOfCreatingFalseEmptySuccess` | Verifies that no content response is rejected instead of creating false empty success. | `cfb-core::download` |
| `DebridRoute_ResolvesTeraBoxShareThenDownloadsActualBytes` | Verifies that debrid route resolves tera box share then downloads actual bytes. | `cfb-core::net` |
| `ExpiredDebridLink_RefreshesResolverThenDownloadsReplacement` | Verifies that expired debrid link refreshes resolver then downloads replacement. | `cfb-core::net` |
| `AutomaticRoute_DirectAccessFailureFallsBackAndPersistsEffectiveRoute` | Verifies that automatic route direct access failure falls back and persists effective route. | `cfb-core::net` |
| `AllSyncDirectRoute_UsesWebDavPathAndBasicAuthentication` | Verifies that all sync direct route uses web dav path and basic authentication. | `cfb-core::providers` |
| `MultipleFiles_TransferConcurrentlyAndRemainByteExact` | Verifies that multiple files transfer concurrently and remain byte exact. | `cfb-core::download` |
| `PauseThenNewRun_LeavesPartAndResumesItWithRange` | Verifies that pause then new run leaves part and resumes it with range. | `cfb-core::download` |
| `Overwrite_DoesNotResumeFromUnrelatedExistingFile` | Verifies that overwrite does not resume from unrelated existing file. | `cfb-core::download` |
| `FailedOverwrite_PreservesOriginalFile` | Verifies that failed overwrite preserves original file. | `cfb-core::download` |
| `NeverOverwrite_ProtectsExistingFileEvenWhenSizeDiffers` | Verifies that never overwrite protects existing file even when size differs. | `cfb-core::download` |
| `Download_PreservesLiteralPercentEncodedTextInLocalPath` | Verifies that download preserves literal percent encoded text in local path. | `cfb-core::download` |
| `UnknownEmptyFile_RecordsKnownZeroSize` | Verifies that unknown empty file records known zero size. | `cfb-core::download` |
| `PartialResponseWithoutContentRange_IsRejected` | Verifies that partial response without content range is rejected. | `cfb-core::download` |
| `CompletePartialFile_IsStillCheckedAgainstRemoteChecksum` | Verifies that complete partial file is still checked against remote checksum. | `cfb-core::net` |
| `SixthPass_CompletePartRejectsInvalidUnsatisfiedRange` | Verifies that sixth pass complete part rejects invalid unsatisfied range. | `cfb-core::download` |
| `SixthPass_ResumeAcceptsCaseInsensitiveByteUnit` | Verifies that sixth pass resume accepts case insensitive byte unit. | `cfb-core::download` |
| `SixthPass_FullResponseIgnoresContentRangeMetadata` | Verifies that sixth pass full response ignores content range metadata. | `cfb-core::download` |
| `SixthPass_RequestsIdentityEncodingAndRejectsEncodedRepresentation` | Verifies that sixth pass requests identity encoding and rejects encoded representation. | `cfb-core::download` |
| `WebDavListing_PreservesPlusAndHonorsHiddenFalse` | Verifies that web dav listing preserves plus and honors hidden false. | `webdav-client` |
| `WebDavListing_SkipsResponsesWithoutHrefAndFailedProperties` | Verifies that web dav listing skips responses without href and failed properties. | `webdav-client` |
| `MegaNeverOverwrite_ProtectsDifferentSizedExistingFile` | Verifies that mega never overwrite protects different sized existing file. | `cfb-core::download` |
| `SegmentedDownload_RecoversFromNullManifestFields` | Verifies that segmented download recovers from null manifest fields. | `cfb-core::download` |
| `ArchiveExtraction_RejectsEntriesOutsideDestination` | Verifies that archive extraction rejects entries outside destination. | `cfb-core::download` |
| `Download_RejectsTargetsThatOverlapOtherTransferFiles` | Verifies that download rejects targets that overlap other transfer files. | `cfb-core::download` |
| `Download_RejectsZeroWorkerControls` | Verifies that download rejects zero worker controls. | `cfb-core::download` |
| `Download_RepeatedStartPreservesCompletedHistory` | Verifies that download repeated start preserves completed history. | `cfb-core::download` |
| `Par2Processing_DisabledRepairDoesNotReportSuccess` | Verifies that par2 processing disabled repair does not report success. | `cfb-core::download` |
| `StopBeforeStart_PersistsPausedHistoryWithoutRequests` | Verifies that stop before start persists paused history without requests. | `cfb-core::download` |
| `Stop_PersistsPausedHistoryForQueuedFilesBeforeCompletionEvent` | Verifies that stop persists paused history for queued files before completion event. | `cfb-core::download` |
| `MegaStopBeforeStart_PersistsPausedHistory` | Verifies that mega stop before start persists paused history. | `cfb-core::download` |
| `StopAfterCommit_DoesNotDowngradeCompletedDownloadDuringPostProcessing` | Verifies that stop after commit does not downgrade completed download during post processing. | `cfb-core::download` |
| `TenthPass_ResolvedUrlDoesNotReceiveSourceCredentials` | Verifies that tenth pass resolved url does not receive source credentials. | `cfb-core::accounts` |
| `TenthPass_SameOriginResolvedUrlStillReceivesSourceCredentials` | Verifies that tenth pass same origin resolved url still receives source credentials. | `cfb-core::accounts` |
| `TenthPass_RetryFullResponseDoesNotUsePreviousRepresentationChecksum` | Verifies that tenth pass retry full response does not use previous representation checksum. | `cfb-core::download` |
| `TenthPass_RestartedFullResponseStillValidatesContentMd5` | Verifies that tenth pass restarted full response still validates content md5. | `cfb-core::download` |
| `TenthPass_RedirectReevaluatesCookieDomainAndPath` | Verifies that tenth pass redirect reevaluates cookie domain and path. | `cfb-core::net` |
| `OctoberAudit_UnknownEstimatedSizeDoesNotRejectChunkedPayload` | Verifies that october audit unknown estimated size does not reject chunked payload. | `cfb-core::download` |
| `OctoberAudit_ShortenedUnknownRemoteRestartsStalePartial` | Verifies that october audit shortened unknown remote restarts stale partial. | `cfb-core::download` |
| `OctoberAudit_DownloadPreservesCloudModifiedTimeForNextSync` | Verifies that october audit download preserves cloud modified time for next sync. | `cfb-core::download` |
| **SecondPassAuditTests.cs** |  |  |
| `ProxyRules_LoadSkipsNullEntries` | Verifies that proxy rules load skips null entries. | `cfb-core::settings` |
| `Backup_InvalidProxyRuleDoesNotChangeSettings` | Verifies that backup invalid proxy rule does not change settings. | `cfb-core::settings` |
| `Backup_DecryptRejectsInvalidPayloadBeforeApply` | Verifies that backup decrypt rejects invalid payload before apply. | `cfb-core::settings` |
| `AccountStore_NullEncryptedSecretDoesNotCrashLoading` | Verifies that account store null encrypted secret does not crash loading. | `cfb-core::accounts` |
| `Backup_DecryptRejectsInvalidGlobalNetworkConfiguration` | Verifies that backup decrypt rejects invalid global network configuration. | `cfb-core::settings` |
| `DownloadTargets_AllowIndependentPaths` | Verifies that download targets allow independent paths. | `cfb-core::download` |
| `DownloadTargets_RejectOverlapsRegardlessOfOrder` | Verifies that download targets reject overlaps regardless of order. | `cfb-core::download` |
| `AccountStore_NullOptionalFieldsAreNormalized` | Verifies that account store null optional fields are normalized. | `cfb-core::accounts` |
| `ChecksumManifest_InvalidPathDoesNotHideValidEntries` | Verifies that checksum manifest invalid path does not hide valid entries. | `cfb-core::net` |
| `SafePath_ProtectsAdditionalWindowsDeviceNames` | Verifies that safe path protects additional windows device names. | `cfb-core::download` |
| **SegmentResumeAuditTests.cs** |  |  |
| `RangeDownload_RejectsNonByteRangeUnits` | Verifies that range download rejects non byte range units. | `cfb-core::download` |
| `RangeDownload_DoesNotTreatPartialContentMd5AsWholeFileDigest` | Verifies that range download does not treat partial content md5 as whole file digest. | `cfb-core::download` |
| `Resume_DoesNotReuseOldBlocksWithoutStrongRepresentationValidator` | Verifies that resume does not reuse old blocks without strong representation validator. | `cfb-core::download` |
| `Resume_ReusesBlocksWhenStrongEtagStillMatches` | Verifies that resume reuses blocks when strong etag still matches. | `cfb-core::download` |
| `Resume_ChangedStrongEtagReplacesOldBlocks` | Verifies that resume changed strong etag replaces old blocks. | `cfb-core::download` |
| `Resume_WeakEtagWithLastModifiedUsesDateValidator` | Verifies that resume weak etag with last modified uses date validator. | `cfb-core::download` |
| `RangeDownload_StillValidatesWholeRepresentationDigest` | Verifies that range download still validates whole representation digest. | `cfb-core::download` |
| **SeventhPassAuditTests.cs** |  |  |
| `History_FailedInitialWriteDoesNotPublishEntriesInMemory` | Verifies that history failed initial write does not publish entries in memory. | `cfb-core::download` |
| `History_FailedUpdateKeepsPreviouslyPersistedEntry` | Verifies that history failed update keeps previously persisted entry. | `cfb-core::download` |
| `History_FailedClearCompletedKeepsPreviousView` | Verifies that history failed clear completed keeps previous view. | `cfb-core::download` |
| `Checksum_FailedInitialWriteDoesNotPublishAnUnstoredBaseline` | Verifies that checksum failed initial write does not publish an unstored baseline. | `cfb-core::settings` |
| `Checksum_FailedReplacementKeepsPreviousBaseline` | Verifies that checksum failed replacement keeps previous baseline. | `cfb-core::settings` |
| `SavedFolderCache_RejectsInjectedLocalFolderSubtype` | Verifies that saved folder cache rejects injected local folder subtype. | `cfb-core::sync` |
| `SavedFolderCache_RoundTripsExistingNestedTree` | Verifies that saved folder cache round trips existing nested tree. | `cfb-core::sync` |
| `SavedFolderCache_RejectsMissingCollections` | Verifies that saved folder cache rejects missing collections. | `cfb-core::sync` |
| `SavedFolderCache_RejectsNullChild` | Verifies that saved folder cache rejects null child. | `cfb-core::sync` |
| `SavedFolderCache_FailedWritePreservesPreviousFile` | Verifies that saved folder cache failed write preserves previous file. | `cfb-core::sync` |
| `SavedFolderLoad_InvalidCacheKeepsCurrentModel` | Verifies that saved folder load invalid cache keeps current model. | `cfb-core::sync` |
| `SavedFolderLoad_ValidCacheReplacesTree` | Verifies that saved folder load valid cache replaces tree. | `cfb-core::sync` |
| `AccountStore_FailedWriteDoesNotChangeCallerProfile` | Verifies that account store failed write does not change caller profile. | `cfb-core::accounts` |
| `LocalScan_SkipsAFileRemovedAfterEnumeration` | Verifies that local scan skips a file removed after enumeration. | `cfb-core::sync` |
| `LocalScan_CountsAvailableFileOnlyOnce` | Verifies that local scan counts available file only once. | `cfb-core::sync` |
| `MegaSession_StoredTypeMetadataCannotInstantiateASubclass` | Verifies that mega session stored type metadata cannot instantiate a subclass. | `mega-client` |
| `MegaSession_LegacyTokenRemainsReadable` | Verifies that mega session legacy token remains readable. | `mega-client` |
| `MegaSession_IncompleteTokenIsRejectedBeforeLogin` | Verifies that mega session incomplete token is rejected before login. | `mega-client` |
| `RenamePreviewAndDownloadResolveTheSameTarget` | Verifies that rename preview and download resolve the same target. | `cfb-core::sync` |
| **ShareCredentialAuditTests.cs** |  |  |
| `SavedShareCredentials_AreEncryptedAtRestAndRoundTrip` | Verifies that saved share credentials are encrypted at rest and round trip. | `cfb-core::accounts` |
| `SavedShareCredentials_AreScopedToAuthority` | Verifies that saved share credentials are scoped to authority. | `cfb-core::accounts` |
| `LegacyUnscopedCredentials_AreNotAutomaticallySentToAnotherHost` | Verifies that legacy unscoped credentials are not automatically sent to another host. | `cfb-core::accounts` |
| `SavedShareCredentials_IgnoreNullValues` | Verifies that saved share credentials ignore null values. | `cfb-core::accounts` |
| `SavedShareCredentials_PreserveSameAuthorityAndShareIdentity` | Verifies that saved share credentials preserve same authority and share identity. | `cfb-core::accounts` |
| `PortableCache_EncryptsForTheCurrentUserAfterRestore` | Verifies that portable cache encrypts for the current user after restore. | `cfb-core::accounts` |
| `SavedShareCredentials_RejectTamperedCiphertext` | Verifies that saved share credentials reject tampered ciphertext. | `cfb-core::accounts` |
| `BackupCapture_ExportsPortableCacheInsideEncryptedBackup` | Verifies that backup capture exports portable cache inside encrypted backup. | `cfb-core::settings` |
| `BackupApply_InvalidCacheIsRejectedBeforeChangingSettings` | Verifies that backup apply invalid cache is rejected before changing settings. | `cfb-core::settings` |
| **SixthPassAuditTests.cs** |  |  |
| `ExternalProcess_CancelWhileWritingInputStopsOwnedChild` | Verifies that external process cancel while writing input stops owned child. | `cfb-core::download` |
| `ExternalProcess_AlreadyCancelledDoesNotLaunchChild` | Verifies that external process already cancelled does not launch child. | `cfb-core::download` |
| `ExternalProcess_SuccessAndNonzeroExitAreHandled` | Verifies that external process success and nonzero exit are handled. | `cfb-core::download` |
| `LocalFolder_DefaultInstanceHasUsableEmptyCollections` | Verifies that local folder default instance has usable empty collections. | `cfb-core::sync` |
| `BandwidthLimiter_PreCancelledCallDoesNotReserveBandwidth` | Verifies that bandwidth limiter pre cancelled call does not reserve bandwidth. | `cfb-core::net` |
| `BandwidthLimiter_CancelledWaitDoesNotDelayFollowingTransfers` | Verifies that bandwidth limiter cancelled wait does not delay following transfers. | `cfb-core::net` |
| `BandwidthLimiter_ActiveTransfersStillRespectAggregateLimit` | Verifies that bandwidth limiter active transfers still respect aggregate limit. | `cfb-core::net` |
| `ExternalProcess_CancelWhileWaitingForExitStopsOwnedChild` | Verifies that external process cancel while waiting for exit stops owned child. | `cfb-core::download` |
| `ExternalProcess_InputIsWrittenAndClosedForNormalCompletion` | Verifies that external process input is written and closed for normal completion. | `cfb-core::download` |
| `BandwidthLimiter_OverflowCannotSilentlyDisableLimit` | Verifies that bandwidth limiter overflow cannot silently disable limit. | `cfb-core::net` |
| `ZipExtraction_RejectsExistingJunctionBeforeWritingOutside` | Verifies that zip extraction rejects existing junction before writing outside. | `cfb-core::download` |
| `ZipExtraction_RejectsAlternateDataStreams` | Verifies that zip extraction rejects alternate data streams. | `cfb-core::download` |
| **SyncPlanTests.cs** |  |  |
| `BuildSyncPlan_DistinguishesMissingMatchingAndDifferentSize` | Verifies that build sync plan distinguishes missing matching and different size. | `cfb-core::sync` |
| `BuildSyncPlan_EmptyFilesWithMatchingSizeAreUpToDate` | Verifies that build sync plan empty files with matching size are up to date. | `cfb-core::sync` |
| `BuildSyncPlan_UnknownRemoteSizeDoesNotForceFalseMismatch` | Verifies that build sync plan unknown remote size does not force false mismatch. | `cfb-core::sync` |
| `SyncPlanItem_UsesSanitizedRenameForCollisionChecksAndDownload` | Verifies that sync plan item uses sanitized rename for collision checks and download. | `cfb-core::sync` |
| **TenthPassAuditTests.cs** |  |  |
| `PublicProviders_RejectNonHttpAndRelativeUris` | Verifies that public providers reject non http and relative uris. | `cfb-core::providers` |
| `PublicMetadata_DoesNotTreatNonFileResponsesAsKnownSize` | Verifies that public metadata does not treat non file responses as known size. | `cfb-core::providers` |
| `PublicMetadata_DoesNotUseHtmlChallengeSizeOrRedirectAsFileIdentity` | Verifies that public metadata does not use html challenge size or redirect as file identity. | `cfb-core::providers` |
| `PublicMetadata_StillAcceptsHtmlFilesAndEmptyFiles` | Verifies that public metadata still accepts html files and empty files. | `cfb-core::providers` |
| `RemoteChecksum_IgnoresHashesWithInvalidByteLength` | Verifies that remote checksum ignores hashes with invalid byte length. | `cfb-core::net` |
| `RemoteChecksum_PrefersValidSha256RegardlessOfHeaderOrder` | Verifies that remote checksum prefers valid sha256 regardless of header order. | `cfb-core::net` |
| `Dns_CancelledLookupDoesNotSucceedThroughFastPaths` | Verifies that dns cancelled lookup does not succeed through fast paths. | `cfb-core::net` |
| `SyncPlan_CancelledEmptySelectionStillReportsCancellation` | Verifies that sync plan cancelled empty selection still reports cancellation. | `cfb-core::sync` |
| `SyncPreview_ResetPreservesSuggestedRenameAndValidationDoesNotMutatePlan` | Verifies that sync preview reset preserves suggested rename and validation does not mutate plan. | `cfb-core::sync` |
| `Accounts_UpsertingAnActiveProfileWithoutAutoActivationKeepsOneActiveAccount` | Verifies that accounts upserting an active profile without auto activation keeps one active account. | `cfb-core::accounts` |
| `WebDavSharedListing_UsesRequestedPathAndUtf8Password` | Verifies that web dav shared listing uses requested path and utf8 password. | `webdav-client` |
| `WebDavSharedListing_DoesNotSendCredentialsWhenRedirectedServerChallenges` | Verifies that web dav shared listing does not send credentials when redirected server challenges. | `webdav-client` |
| `BrowserCookieContainer_RespectsSecureDomainAndPath` | Verifies that browser cookie container respects secure domain and path. | `cfb-core::net` |
| `WebDavCookieContainer_ScopesCookiesAcrossRedirects` | Verifies that web dav cookie container scopes cookies across redirects. | `webdav-client` |
| `WebDavSharedListing_ExcludesTheRequestedParentCollection` | Verifies that web dav shared listing excludes the requested parent collection. | `webdav-client` |
| **ThirdPassAuditTests.cs** |  |  |
| `AutomaticRoute_ContinuesAfterUnavailableResolver` | Verifies that automatic route continues after unavailable resolver. | `cfb-core::net` |
| `AutomaticRoute_CompatibilityFlagKeepsAutomaticScoringAfterCooldown` | Verifies that automatic route compatibility flag keeps automatic scoring after cooldown. | `cfb-core::net` |
| `ArchiveRepair_DoesNotChooseUnrelatedPar2` | Verifies that archive repair does not choose unrelated par2. | `cfb-core::download` |
| `ArchiveExtraction_AcceptsEntryForExtractionRoot` | Verifies that archive extraction accepts entry for extraction root. | `cfb-core::download` |
| `ArchiveRepair_SelectsMatchingBaseOrVolume` | Verifies that archive repair selects matching base or volume. | `cfb-core::download` |
| `AutomaticRoute_UserCancellationDoesNotTryAnotherProvider` | Verifies that automatic route user cancellation does not try another provider. | `cfb-core::net` |
| `WebIndex_UnknownSizeUnitsRemainUnknown` | Verifies that web index unknown size units remain unknown. | `cfb-core::providers` |
| `WebIndex_RootPathComparisonPreservesRemoteCase` | Verifies that web index root path comparison preserves remote case. | `cfb-core::providers` |
| `WebIndex_LoadsFoldersDifferingOnlyByCase` | Verifies that web index loads folders differing only by case. | `cfb-core::providers` |
| **UiWorkflowAuditTests.cs** |  |  |
| `SyncResults_ToggleFlatViewPreservesRootFileSelection` | Verifies that sync results toggle flat view preserves root file selection. | `rust/app` |
| `SyncResults_RootSizeCountsEverySelectedFileExactlyOnce` | Verifies that sync results root size counts every selected file exactly once. | `rust/app` |
| `SyncResults_PartialSelectionSupportsFoldersWithoutProviderTreeMetadata` | Verifies that sync results partial selection supports folders without provider tree metadata. | `rust/app` |
| `OctoberAudit_SyncResultsDoNotReuseShareCredentialsForGenericDownloads` | Verifies that october audit sync results do not reuse share credentials for generic downloads. | `rust/app` |
| `OctoberAudit_MainTreeDisplaysLiteralCloudNames` | Verifies that october audit main tree displays literal cloud names. | `rust/app` |
| `OctoberAudit_MainTreeDisplaysLiteralLocalNames` | Verifies that october audit main tree displays literal local names. | `rust/app` |
| **UtilityTests.cs** |  |  |
| `SafeDownloadPath_RejectsParentTraversal` | Verifies that safe download path rejects parent traversal. | `cfb-core::download` |
| `SafeDownloadPath_NormalizesReservedWindowsName` | Verifies that safe download path normalizes reserved windows name. | `cfb-core::download` |
| `ApplyFileNameOverride_PreservesCloudDirectory` | Verifies that apply file name override preserves cloud directory. | `cfb-core::download` |
