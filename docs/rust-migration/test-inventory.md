# C# Test Inventory

One row is listed for each xUnit `[Fact]` or `[Theory]` method in `old/CloudFolderBrowser.Tests/*.cs`; theory data cases are represented by their single test method. Assertion summaries state the behavior the method checks. Rust destinations use the crate/module areas named in `AGENTS.md`.

| C# test method | What it asserts | Rust target |
|---|---|---|
| **AccountAndProviderTests.cs** |  |  |
| `AccountStore_EncryptsSecretsAndSwitchesActiveProfile` | Verifies that account store encrypts secrets and switches active profile. | `cfb-accounts` |
| `AccountStore_RemovingActiveProfilePromotesNewestReplacement` | Verifies that account store removing active profile promotes newest replacement. | `cfb-accounts` |
| `AccountStore_PreservesCorruptFileBeforeNextWrite` | Verifies that account store preserves corrupt file before next write. | `cfb-accounts` |
| `DropboxProvider_NormalizesPublicLinks` | Verifies that dropbox provider normalizes public links. | `cfb-providers` |
| `GoogleDriveProvider_NormalizesPublicFileLinks` | Verifies that google drive provider normalizes public file links. | `cfb-providers` |
| `GoogleDriveProvider_RejectsPublicFolderWithoutOauth` | Verifies that google drive provider rejects public folder without oauth. | `cfb-providers` |
| `Registry_RecognizesNewPublicProviders` | Verifies that registry recognizes new public providers. | `cfb-providers` |
| `TeraBoxProvider_PreservesShareForDebridRouting` | Verifies that tera box provider preserves share for debrid routing. | `cfb-providers` |
| **AllsyncAuthenticationServiceTests.cs** |  |  |
| `RejectedSavedPassword_IsChallengedAndRetriedOutsideTheUi` | Verifies that rejected saved password is challenged and retried outside the ui. | `cfb-providers` |
| `RepeatedUnauthorizedResponses_RequestAnotherCredential` | Verifies that repeated unauthorized responses request another credential. | `cfb-providers` |
| `CancelledCredentialChallenge_StopsWithoutAnotherRequest` | Verifies that cancelled credential challenge stops without another request. | `cfb-providers` |
| `ProviderStatus_IsMappedWithoutAWinFormsDependency` | Verifies that provider status is mapped without a win forms dependency. | `cfb-providers` |
| **AllsyncPortableProviderTests.cs** |  |  |
| `PortableProvider_ChallengesForPasswordAndBuildsTreeWithoutMainForm` | Verifies that portable provider challenges for password and builds tree without main form. | `cfb-providers` |
| `PortableProvider_PreservesPathsAndUnknownSize` | Verifies that portable provider preserves paths and unknown size. | `cfb-providers` |
| `LegacyPreload_DoesNotDecodeQueryPathTwice` | Verifies that legacy preload does not decode query path twice. | `cfb-providers` |
| **BugRegressionTests.cs** |  |  |
| `MegaFileLink_IsCanonicalForSingleFilesAndFolderChildren` | Verifies that mega file link is canonical for single files and folder children. | `mega-client` |
| `ThemeApply_PreservesExplicitTypography` | Verifies that theme apply preserves explicit typography. | `app/` |
| `TreeViewAdv_RendersNodesUsingItsForegroundColor` | Verifies that tree view adv renders nodes using its foreground color. | `app/` |
| `ThemedProgressBar_RendersSmallValuesProportionally` | Verifies that themed progress bar renders small values proportionally. | `app/` |
| `QloudProvider_DoesNotMatchPartialHostLabel` | Verifies that qloud provider does not match partial host label. | `cfb-providers` |
| `DownloadLogUri_RedactsPathQueryAndFragment` | Verifies that download log uri redacts path query and fragment. | `cfb-download` |
| `CookiePath_DoesNotMatchSiblingPrefix` | Verifies that cookie path does not match sibling prefix. | `cfb-net` |
| `DownloadHistory_PreservesCorruptFileAndSupportsBatchUpsert` | Verifies that download history preserves corrupt file and supports batch upsert. | `cfb-download` |
| `ChecksumManifest_FindReturnsAnIndependentSnapshot` | Verifies that checksum manifest find returns an independent snapshot. | `cfb-net` |
| `ParsePath_ReturnsEmptyCollectionWhenNoSegmentMatches` | Verifies that parse path returns empty collection when no segment matches. | `cfb-download` |
| `YandexLastUploadedList_ReadOnlyIListSupportsIndexing` | Verifies that yandex last uploaded list read only i list supports indexing. | `yandex-disk` |
| `FolderSorter_UsesExpectedAscendingOrderAndToleratesBadDates` | Verifies that folder sorter uses expected ascending order and tolerates bad dates. | `cfb-model` |
| `CircularProgressIndicator_RendersAndDisposesWithoutLegacyPackage` | Verifies that circular progress indicator renders and disposes without legacy package. | `app/` |
| `SyncSettingsDownloadCard_ContainsEveryDownloadOption` | Verifies that sync settings download card contains every download option. | `app/` |
| **ComprehensiveAuditTests.cs** |  |  |
| `LocalFolder_CountsFilesAcrossTheTree` | Verifies that local folder counts files across the tree. | `cfb-model` |
| `ChecksumManifest_RecordReturnsIndependentSnapshot` | Verifies that checksum manifest record returns independent snapshot. | `cfb-net` |
| `SyncPlan_PreservesDistinctCaseSensitiveRemoteNames` | Verifies that sync plan preserves distinct case sensitive remote names. | `cfb-model` |
| `Persistence_IgnoresNullEntriesInOtherwiseValidJson` | Verifies that null JSON entries are ignored when loading download history, checksum manifests, and accounts. | `cfb-accounts`, `cfb-download`, `cfb-net` |
| `DnsEndpoint_RejectsComponentsThatWouldBeSilentlyIgnored` | Verifies that dns endpoint rejects components that would be silently ignored. | `cfb-net` |
| `SegmentedFailure_CancelsOtherWorkersImmediately` | Verifies that segmented failure cancels other workers immediately. | `cfb-download` |
| `SyncPreview_CollisionPathUsesSameSanitizationAsDownloader` | Verifies that sync preview collision path uses same sanitization as downloader. | `cfb-model` |
| **DebridResolverTests.cs** |  |  |
| `ResolveAsync_ParsesOfficialProviderResponse` | Verifies that resolve async parses official provider response. | `cfb-net` |
| `TorBox_TeraBoxShareRequestsZipAndReturnsPreparedLink` | Verifies that tor box tera box share requests zip and returns prepared link. | `cfb-net` |
| `TorBox_TeraBoxShareReportsTemporarilyUnavailableHost` | Verifies that tor box tera box share reports temporarily unavailable host. | `cfb-net` |
| `ResolveAsync_DoesNotAcceptProviderErrorAsDownloadLink` | Verifies that resolve async does not accept provider error as download link. | `cfb-net` |
| `AutomaticRoute_UsesDirectThenFallsBackToDebridAfterAccessFailure` | Verifies that automatic route uses direct then falls back to debrid after access failure. | `cfb-net` |
| `AutomaticRoute_RequiredLinkSkipsDirectAndContinuesAfterProviderFailure` | Verifies that automatic route required link skips direct and continues after provider failure. | `cfb-net` |
| `AutomaticRoute_CoolsDownFailingProviderForOtherFilesOnSameHost` | Verifies that automatic route cools down failing provider for other files on same host. | `cfb-net` |
| `AutomaticRouteScoring_PrefersPreviouslySuccessfulProviderAfterCooldown` | Verifies that automatic route scoring prefers previously successful provider after cooldown. | `cfb-net` |
| **DnsCacheAuditTests.cs** |  |  |
| `UdpResolver_DoesNotUseAddressesPastTheirTtl` | Verifies that udp resolver does not use addresses past their ttl. | `cfb-net` |
| `UdpResolver_ReusesAnUnexpiredAnswer` | Verifies that udp resolver reuses an unexpired answer. | `cfb-net` |
| `SecureResolver_ZeroTtlIsNotCached` | Verifies that secure resolver zero ttl is not cached. | `cfb-net` |
| `SecureResolver_OneTruncatedConnectionDoesNotDiscardOtherAddressFamily` | Verifies that secure resolver one truncated connection does not discard other address family. | `cfb-net` |
| `SecureResolver_ExternalCancellationIsPropagated` | Verifies that secure resolver external cancellation is propagated. | `cfb-net` |
| **EighthPassAuditTests.cs** |  |  |
| `Retry_RejectsInvalidSavePaths` | Verifies that retry rejects invalid save paths. | `cfb-download` |
| `Retry_RejectsNegativeExpectedSize` | Verifies that retry rejects negative expected size. | `cfb-download` |
| `Retry_RejectsMalformedSourceBeforeCredentialLookup` | Verifies that retry rejects malformed source before credential lookup. | `cfb-download` |
| `Retry_PreservesValidAbsoluteDestination` | Verifies that retry preserves valid absolute destination. | `cfb-download` |
| `WebIndex_RejectsAmbiguousEscapedTraversal` | Verifies that web index rejects ambiguous escaped traversal. | `cfb-providers` |
| `WebIndex_AllowsOrdinaryEscapedFileName` | Verifies that web index allows ordinary escaped file name. | `cfb-providers` |
| `H5Ai_SkipsMalformedLinkAndKeepsValidFiles` | Verifies that h5 ai skips malformed link and keeps valid files. | `cfb-providers` |
| `ProviderRegistry_ContinuesAfterBrokenPluginMatcher` | Verifies that provider registry continues after broken plugin matcher. | `cfb-providers` |
| **FifthPassAuditTests.cs** |  |  |
| `NodeCopy_PreservesSizePathAndSelectionMetadata` | Verifies that node copy preserves size path and selection metadata. | `cfb-download` |
| `SizeSort_UsesBytesInsteadOfRoundedDisplay` | Verifies that size sort uses bytes instead of rounded display. | `cfb-model` |
| `DateSort_PreservesTimeOfDay` | Verifies that date sort preserves time of day. | `cfb-model` |
| `LocalFolderSort_PutsFoldersBeforeFiles` | Verifies that local folder sort puts folders before files. | `cfb-model` |
| `CookieSession_IgnoresNullEntries` | Verifies that cookie session ignores null entries. | `cfb-net` |
| `CookieSession_DoesNotTreatMissingDomainAsEveryHost` | Verifies that cookie session does not treat missing domain as every host. | `cfb-net` |
| `CookieSession_IgnoresInvalidHeaderComponents` | Verifies that cookie session ignores invalid header components. | `cfb-net` |
| `JdExport_PreservesEncodedUrl` | Verifies that jd export preserves encoded url. | `cfb-export` |
| `JdExport_UnknownSizeIsNotReportedAsEmpty` | Verifies that jd export unknown size is not reported as empty. | `cfb-export` |
| `HistoryRetry_DoesNotShareCredentialsAcrossShareBoundaries` | Verifies that history retry does not share credentials across share boundaries. | `cfb-accounts` |
| `HistoryRetry_StillGroupsFilesFromTheSameShare` | Verifies that history retry still groups files from the same share. | `cfb-download` |
| `CookieSession_PreservesValidEmptyValueWithDomainPathAndSecureRules` | Verifies that cookie session preserves valid empty value with domain path and secure rules. | `cfb-net` |
| **FolderTests.cs** |  |  |
| `CalculateFolderSize_IsIdempotent` | Verifies that calculate folder size is idempotent. | `cfb-model` |
| `SaveToJson_RejectsFolderWithoutSourceUrl` | Verifies that save to json rejects folder without source url. | `cfb-model` |
| `YandexResourceConversion_PreservesFileSize` | Verifies that yandex resource conversion preserves file size. | `yandex-disk` |
| **FourthPassAuditTests.cs** |  |  |
| `DefaultCloudFolder_CanBeEnumeratedAndPopulated` | Verifies that default cloud folder can be enumerated and populated. | `cfb-download` |
| `SyncPlan_PreservesRemotePathsBeforeLocalCollisionReview` | Verifies that sync plan preserves remote paths before local collision review. | `cfb-model` |
| `FogLink_PreservesFileModificationTimestamp` | Verifies that fog link preserves file modification timestamp. | `cfb-export` |
| `FogLink_MissingSizeRemainsUnknown` | Verifies that fog link missing size remains unknown. | `cfb-export` |
| `FlatFogLink_LoadsChildrenRegardlessOfResponseOrder` | Verifies that flat fog link loads children regardless of response order. | `cfb-export` |
| `NetworkConfiguration_RejectsUndefinedModes` | Verifies that network configuration rejects undefined modes. | `cfb-net` |
| `History_PersistsUnknownSizeAndResolverRequirement` | Verifies that history persists unknown size and resolver requirement. | `cfb-net` |
| `History_MigratesLegacySizeMetadata` | Verifies that history migrates legacy size metadata. | `cfb-download` |
| `History_PreservesKnownEmptyFiles` | Verifies that history preserves known empty files. | `cfb-download` |
| `FlatFogLink_RejectsInvalidTreeWithoutReplacingLoadedFolder` | Verifies that flat fog link rejects invalid tree without replacing loaded folder. | `cfb-export` |
| `TreeFogLink_DoesNotDoubleCountReportedFolderSizes` | Verifies that tree fog link does not double count reported folder sizes. | `cfb-export` |
| `TreeFogLink_PreservesRemoteFolderPath` | Verifies that tree fog link preserves remote folder path. | `cfb-export` |
| **JDownloaderExportAuditTests.cs** |  |  |
| `Export_DoesNotRemoveAnExistingLinksDirectory` | Verifies that export does not remove an existing links directory. | `cfb-export` |
| `Export_SanitizesOutputFolderAndStaysWithinExportRoot` | Verifies that export sanitizes output folder and stays within export root. | `cfb-export` |
| `Export_FailureDoesNotLeavePartialArchiveOrChangeExistingData` | Verifies that export failure does not leave partial archive or change existing data. | `cfb-export` |
| `Export_WritesKnownEmptySizeAndEncodedUrlIntoZipEntry` | Verifies that export writes known empty size and encoded url into zip entry. | `cfb-export` |
| `Export_SeparateRunsKeepBothArchives` | Verifies that export separate runs keep both archives. | `cfb-export` |
| **MegaNodeRegressionTests.cs** |  |  |
| `FolderLink_ParsesSelectedNodeWithoutReadingFromTheNetwork` | Verifies that folder link parses selected node without reading from the network. | `mega-client` |
| `FileLink_ParsesFileKeyWithoutReadingFromTheNetwork` | Verifies that file link parses file key without reading from the network. | `mega-client` |
| `WrongAttributeKey_ThrowsInsteadOfCreatingAnErrorNamedFile` | Verifies that wrong attribute key throws instead of creating an error named file. | `mega-client` |
| `NodeWithMultipleEncryptedKeys_UsesEntryMatchingPublicShareKey` | Verifies that node with multiple encrypted keys uses entry matching public share key. | `mega-client` |
| `ShareRootWithMultipleKeys_UsesSelectedKeyHandle` | Verifies that share root with multiple keys uses selected key handle. | `mega-client` |
| `SharedRootKey_IsAvailableToFollowingChildrenWhenResponseHasNoKeyList` | Verifies that shared root key is available to following children when response has no key list. | `mega-client` |
| **NetworkingTests.cs** |  |  |
| `RemoteChecksum_RecognizesContentMd5` | Verifies that remote checksum recognizes content md5. | `cfb-net` |
| `RemoteChecksum_RejectsMismatchedFile` | Verifies that remote checksum rejects mismatched file. | `cfb-net` |
| `DnsServerEndpoint_ParsesAddressAndOptionalPort` | Verifies that dns server endpoint parses address and optional port. | `cfb-net` |
| `DnsServerEndpoint_RejectsUnsafeOrInvalidValues` | Verifies that dns server endpoint rejects unsafe or invalid values. | `cfb-net` |
| `NetworkConfiguration_NormalizesSupportedProxyUrls` | Verifies that network configuration normalizes supported proxy urls. | `cfb-net` |
| `NetworkConfiguration_RejectsUnsupportedProxyScheme` | Verifies that network configuration rejects unsupported proxy scheme. | `cfb-net` |
| `NetworkConfiguration_RejectsProxySecretsOrPathsInUrl` | Verifies that network configuration rejects proxy secrets or paths in url. | `cfb-net` |
| `ProxySecretProtector_RoundTripsWithoutPersistingPlaintext` | Verifies that proxy secret protector round trips without persisting plaintext. | `cfb-net` |
| `DnsResponseParser_ReadsARecordAndTtl` | Verifies that dns response parser reads a record and ttl. | `cfb-net` |
| `DnsResponseParser_RejectsMismatchedTransaction` | Verifies that dns response parser rejects mismatched transaction. | `cfb-net` |
| `SecureDnsEndpoint_MapsDohPresets` | Verifies that secure dns endpoint maps doh presets. | `cfb-net` |
| `SecureDnsEndpoint_ValidatesCustomDohAndDot` | Verifies that secure dns endpoint validates custom doh and dot. | `cfb-net` |
| `BandwidthLimiter_UnlimitedModeDoesNotDelay` | Verifies that bandwidth limiter unlimited mode does not delay. | `cfb-net` |
| `SettingsBackupEncryption_RoundTripsAndHidesSecrets` | Verifies that settings backup encryption round trips and hides secrets. | `cfb-accounts` |
| `SettingsBackupEncryption_RejectsWrongPasswordAndTampering` | Verifies that settings backup encryption rejects wrong password and tampering. | `cfb-accounts` |
| `NetworkDiagnosticsReport_DoesNotExposeProxyCredentials` | Verifies that network diagnostics report does not expose proxy credentials. | `cfb-net` |
| `ProviderHealth_ClassifiesTransportHealth` | Verifies that provider health classifies transport health. | `cfb-net` |
| `ProviderHealthTargets_AddConfiguredServicesWithoutLeakingUrlCredentials` | Verifies that provider health targets add configured services without leaking url credentials. | `cfb-net` |
| **NinthPassAuditTests.cs** |  |  |
| `Dns_RejectsResponseWithWrongQuestionType` | Verifies that dns rejects response with wrong question type. | `cfb-net` |
| `Dns_RejectsResponseWithWrongQuestionClass` | Verifies that dns rejects response with wrong question class. | `cfb-net` |
| `Dns_RejectsResponseWithUnexpectedQuestionCount` | Verifies that dns rejects response with unexpected question count. | `cfb-net` |
| `Dns_RejectsNonstandardResponseOpcode` | Verifies that dns rejects nonstandard response opcode. | `cfb-net` |
| `Dns_RejectsInvalidAnswerCompressionPointer` | Verifies that dns rejects invalid answer compression pointer. | `cfb-net` |
| `Dns_PreservesMatchingStandardResponse` | Verifies that dns preserves matching standard response. | `cfb-net` |
| `Dns_RejectsResponseForAnotherHost` | Verifies that dns rejects response for another host. | `cfb-net` |
| `Dns_IgnoresAddressForUnrelatedAnswerOwner` | Verifies that dns ignores address for unrelated answer owner. | `cfb-net` |
| `Dns_AcceptsCnameChainAndUsesShortestTtl` | Verifies that dns accepts cname chain and uses shortest ttl. | `cfb-net` |
| `FlareSolverr_RejectsNonHttpTargetBeforeRequest` | Verifies that flare solverr rejects non http target before request. | `cfb-net` |
| `FlareSolverr_DoesNotEmitCookiesForOtherSchemes` | Verifies that flare solverr does not emit cookies for other schemes. | `cfb-net` |
| `FlareSolverr_DoesNotEmitCookiesForRelativeUri` | Verifies that flare solverr does not emit cookies for relative uri. | `cfb-net` |
| **OctoberAuditTests.cs** |  |  |
| `Allsync_DefaultPasswordLoaderReadsEncryptedCache` | Verifies that allsync default password loader reads encrypted cache. | `cfb-providers` |
| `Allsync_UsesOnlyCredentialsScopedToSource` | Verifies that allsync uses only credentials scoped to source. | `cfb-accounts` |
| `Allsync_AcceptsAbsoluteSameOriginDavHrefs` | Verifies that allsync accepts absolute same origin dav hrefs. | `cfb-providers` |
| `WebIndex_OnlyByteCountsAreExact` | Verifies that web index only byte counts are exact. | `cfb-providers` |
| `PublicMetadata_PreservesLiteralPercentNames` | Verifies that public metadata preserves literal percent names. | `cfb-providers` |
| `Providers_RelativeUrisAreRejectedWithoutThrowing` | Verifies that providers relative uris are rejected without throwing. | `cfb-providers` |
| `SavedCache_RejectsInvalidTreeMetadata` | Verifies that saved cache rejects invalid tree metadata. | `cfb-providers` |
| `Allsync_EmptyShareLoadsAnEmptyRoot` | Verifies that allsync empty share loads an empty root. | `cfb-providers` |
| `Allsync_ReturnsAuthenticatedDownloadContextWithoutSerializingSecrets` | Verifies that allsync returns authenticated download context without serializing secrets. | `cfb-providers` |
| `SearchCallback_AfterDisposalDoesNotThrowOrRaiseEvents` | Verifies that search callback after disposal does not throw or raise events. | `app/` |
| `SearchCallback_QueuedOldChangeDoesNotCompleteNewSearchPrematurely` | Verifies that search callback queued old change does not complete new search prematurely. | `app/` |
| `WebIndex_ExactLargeByteCountsDoNotLosePrecision` | Verifies that web index exact large byte counts do not lose precision. | `cfb-providers` |
| `PortableProviderContext_ReplacesStaleCredentialsAndRemembersNewShare` | Verifies that portable provider context replaces stale credentials and remembers new share. | `cfb-accounts` |
| `SavedCache_DoesNotInheritPreviousShareCredentials` | Verifies that saved cache does not inherit previous share credentials. | `cfb-model` |
| `Allsync_PreservesCaseSensitiveFolderIdentity` | Verifies that allsync preserves case sensitive folder identity. | `cfb-providers` |
| `DownloadTargets_RejectDirectoryJunctionsBeforeWriting` | Verifies that download targets reject directory junctions before writing. | `cfb-download` |
| `DownloadTargets_RejectUnsafeExplicitWindowsTargets` | Verifies that download targets reject unsafe explicit windows targets. | `cfb-download` |
| **PersistenceTests.cs** |  |  |
| `ChecksumManifest_DetectsSameLengthCorruption` | Verifies that checksum manifest detects same length corruption. | `cfb-net` |
| `DownloadHistory_ConvertsInterruptedJobToPausedOnReload` | Verifies that download history converts interrupted job to paused on reload. | `cfb-download` |
| `DownloadHistory_EncryptsSourceUrlAndRestoresItForResume` | Verifies that download history encrypts source url and restores it for resume. | `cfb-download` |
| `DownloadHistory_PreservesRequestedAndEffectiveRoutes` | Verifies that download history preserves requested and effective routes. | `cfb-download` |
| `DownloadHistory_MigratesLegacyPlaintextSourceUrl` | Verifies that download history migrates legacy plaintext source url. | `cfb-download` |
| `FileDownload_HistoryWriteFailureDoesNotAbortTransferState` | Verifies that file download history write failure does not abort transfer state. | `cfb-download` |
| **ProviderRegistryTests.cs** |  |  |
| `Resolve_RecognizesBuiltInProviders` | Verifies that resolve recognizes built in providers. | `cfb-providers` |
| `Resolve_UnsupportedSchemeReturnsNull` | Verifies that resolve unsupported scheme returns null. | `cfb-providers` |
| `LoadAsync_RunsPortableV2ProviderThroughRegistry` | Verifies that load async runs portable v2 provider through registry. | `cfb-providers` |
| `LoadAsync_KeepsV1ProvidersCompatible` | Verifies that load async keeps v1 providers compatible. | `cfb-providers` |
| `LoadPortableAsync_RejectsHostIntegratedProviderClearly` | Verifies that load portable async rejects host integrated provider clearly. | `cfb-providers` |
| `Register_RejectsUnsupportedContractVersion` | Verifies that register rejects unsupported contract version. | `cfb-providers` |
| `BuiltIns_ExposeUniqueV2HealthAndResolverMetadata` | Verifies that built ins expose unique v2 health and resolver metadata. | `cfb-providers` |
| `BuiltIns_DeclareTheirExecutionBoundary` | Verifies that built ins declare their execution boundary. | `cfb-providers` |
| `H5AiProvider_ParsesNestedIndexWithoutMainForm` | Verifies that h5 ai provider parses nested index without main form. | `cfb-providers` |
| `WebIndexSizeParser_HandlesDecimalAndBinaryUnits` | Verifies that web index size parser handles decimal and binary units. | `cfb-providers` |
| **RealDownloadIntegrationTests.cs** |  |  |
| `DirectDownload_WritesExactBytesHistoryAndChecksum` | Verifies that direct download writes exact bytes history and checksum. | `cfb-download` |
| `HistoryRetry_UnknownSizePreservesPartialBytesAndLearnsRemoteSize` | Verifies that history retry unknown size preserves partial bytes and learns remote size. | `cfb-download` |
| `HistoryRetry_ResolverRequiredDoesNotRequestSharePageAsAFile` | Verifies that history retry resolver required does not request share page as a file. | `cfb-net` |
| `LargeFile_UsesValidatedConcurrentSegmentsAndAssemblesExactBytes` | Verifies that large file uses validated concurrent segments and assembles exact bytes. | `cfb-download` |
| `RangeIgnoringServer_FallsBackToSingleStreamWithoutCorruption` | Verifies that range ignoring server falls back to single stream without corruption. | `cfb-download` |
| `SegmentedToggleOff_UsesSingleStreamForLargeFile` | Verifies that segmented toggle off uses single stream for large file. | `cfb-download` |
| `PersistentByteMap_ResumesAfterWorkerLimitChanges` | Verifies that persistent byte map resumes after worker limit changes. | `cfb-download` |
| `RemoteChecksumToggle_RejectsMismatchedProviderHash` | Verifies that remote checksum toggle rejects mismatched provider hash. | `cfb-net` |
| `SmartScheduler_RespectsPerHostLimit` | Verifies that smart scheduler respects per host limit. | `cfb-download` |
| `ArchiveToggle_ExtractsZipWithoutDeletingArchive` | Verifies that archive toggle extracts zip without deleting archive. | `cfb-download` |
| `BrokenSegment_RetryResumesSidecarsInsteadOfRestartingFile` | Verifies that broken segment retry resumes sidecars instead of restarting file. | `cfb-download` |
| `ExistingPart_ResumesWithHttpRangeAndKeepsExactContent` | Verifies that existing part resumes with http range and keeps exact content. | `cfb-download` |
| `ServerIgnoringRange_RestartsPartialFileWithoutDuplicatingBytes` | Verifies that server ignoring range restarts partial file without duplicating bytes. | `cfb-download` |
| `UnknownSizePartAlreadyComplete_AcceptsRangeNotSatisfiableTotal` | Verifies that unknown size part already complete accepts range not satisfiable total. | `cfb-download` |
| `BrokenConnection_RetriesUsingBytesAlreadyWritten` | Verifies that broken connection retries using bytes already written. | `cfb-download` |
| `UnknownLengthChunkedResponse_CompletesWithoutFalseSizeFailure` | Verifies that unknown length chunked response completes without false size failure. | `cfb-download` |
| `HtmlMasqueradingAsFile_IsRejectedWithoutCreatingFinalFile` | Verifies that html masquerading as file is rejected without creating final file. | `cfb-download` |
| `NoContentResponse_IsRejectedInsteadOfCreatingFalseEmptySuccess` | Verifies that no content response is rejected instead of creating false empty success. | `cfb-download` |
| `DebridRoute_ResolvesTeraBoxShareThenDownloadsActualBytes` | Verifies that debrid route resolves tera box share then downloads actual bytes. | `cfb-net` |
| `ExpiredDebridLink_RefreshesResolverThenDownloadsReplacement` | Verifies that expired debrid link refreshes resolver then downloads replacement. | `cfb-net` |
| `AutomaticRoute_DirectAccessFailureFallsBackAndPersistsEffectiveRoute` | Verifies that automatic route direct access failure falls back and persists effective route. | `cfb-net` |
| `AllSyncDirectRoute_UsesWebDavPathAndBasicAuthentication` | Verifies that all sync direct route uses web dav path and basic authentication. | `cfb-providers` |
| `MultipleFiles_TransferConcurrentlyAndRemainByteExact` | Verifies that multiple files transfer concurrently and remain byte exact. | `cfb-download` |
| `PauseThenNewRun_LeavesPartAndResumesItWithRange` | Verifies that pause then new run leaves part and resumes it with range. | `cfb-download` |
| `Overwrite_DoesNotResumeFromUnrelatedExistingFile` | Verifies that overwrite does not resume from unrelated existing file. | `cfb-download` |
| `FailedOverwrite_PreservesOriginalFile` | Verifies that failed overwrite preserves original file. | `cfb-download` |
| `NeverOverwrite_ProtectsExistingFileEvenWhenSizeDiffers` | Verifies that never overwrite protects existing file even when size differs. | `cfb-download` |
| `Download_PreservesLiteralPercentEncodedTextInLocalPath` | Verifies that download preserves literal percent encoded text in local path. | `cfb-download` |
| `UnknownEmptyFile_RecordsKnownZeroSize` | Verifies that unknown empty file records known zero size. | `cfb-download` |
| `PartialResponseWithoutContentRange_IsRejected` | Verifies that partial response without content range is rejected. | `cfb-download` |
| `CompletePartialFile_IsStillCheckedAgainstRemoteChecksum` | Verifies that complete partial file is still checked against remote checksum. | `cfb-net` |
| `SixthPass_CompletePartRejectsInvalidUnsatisfiedRange` | Verifies that sixth pass complete part rejects invalid unsatisfied range. | `cfb-download` |
| `SixthPass_ResumeAcceptsCaseInsensitiveByteUnit` | Verifies that sixth pass resume accepts case insensitive byte unit. | `cfb-download` |
| `SixthPass_FullResponseIgnoresContentRangeMetadata` | Verifies that sixth pass full response ignores content range metadata. | `cfb-download` |
| `SixthPass_RequestsIdentityEncodingAndRejectsEncodedRepresentation` | Verifies that sixth pass requests identity encoding and rejects encoded representation. | `cfb-download` |
| `WebDavListing_PreservesPlusAndHonorsHiddenFalse` | Verifies that web dav listing preserves plus and honors hidden false. | `webdav-client` |
| `WebDavListing_SkipsResponsesWithoutHrefAndFailedProperties` | Verifies that web dav listing skips responses without href and failed properties. | `webdav-client` |
| `MegaNeverOverwrite_ProtectsDifferentSizedExistingFile` | Verifies that mega never overwrite protects different sized existing file. | `cfb-download` |
| `SegmentedDownload_RecoversFromNullManifestFields` | Verifies that segmented download recovers from null manifest fields. | `cfb-download` |
| `ArchiveExtraction_RejectsEntriesOutsideDestination` | Verifies that archive extraction rejects entries outside destination. | `cfb-download` |
| `Download_RejectsTargetsThatOverlapOtherTransferFiles` | Verifies that download rejects targets that overlap other transfer files. | `cfb-download` |
| `Download_RejectsZeroWorkerControls` | Verifies that download rejects zero worker controls. | `cfb-download` |
| `Download_RepeatedStartPreservesCompletedHistory` | Verifies that download repeated start preserves completed history. | `cfb-download` |
| `Par2Processing_DisabledRepairDoesNotReportSuccess` | Verifies that par2 processing disabled repair does not report success. | `cfb-download` |
| `StopBeforeStart_PersistsPausedHistoryWithoutRequests` | Verifies that stop before start persists paused history without requests. | `cfb-download` |
| `Stop_PersistsPausedHistoryForQueuedFilesBeforeCompletionEvent` | Verifies that stop persists paused history for queued files before completion event. | `cfb-download` |
| `MegaStopBeforeStart_PersistsPausedHistory` | Verifies that mega stop before start persists paused history. | `cfb-download` |
| `StopAfterCommit_DoesNotDowngradeCompletedDownloadDuringPostProcessing` | Verifies that stop after commit does not downgrade completed download during post processing. | `cfb-download` |
| `TenthPass_ResolvedUrlDoesNotReceiveSourceCredentials` | Verifies that tenth pass resolved url does not receive source credentials. | `cfb-accounts` |
| `TenthPass_SameOriginResolvedUrlStillReceivesSourceCredentials` | Verifies that tenth pass same origin resolved url still receives source credentials. | `cfb-accounts` |
| `TenthPass_RetryFullResponseDoesNotUsePreviousRepresentationChecksum` | Verifies that tenth pass retry full response does not use previous representation checksum. | `cfb-download` |
| `TenthPass_RestartedFullResponseStillValidatesContentMd5` | Verifies that tenth pass restarted full response still validates content md5. | `cfb-download` |
| `TenthPass_RedirectReevaluatesCookieDomainAndPath` | Verifies that tenth pass redirect reevaluates cookie domain and path. | `cfb-net` |
| `OctoberAudit_UnknownEstimatedSizeDoesNotRejectChunkedPayload` | Verifies that october audit unknown estimated size does not reject chunked payload. | `cfb-download` |
| `OctoberAudit_ShortenedUnknownRemoteRestartsStalePartial` | Verifies that october audit shortened unknown remote restarts stale partial. | `cfb-download` |
| `OctoberAudit_DownloadPreservesCloudModifiedTimeForNextSync` | Verifies that october audit download preserves cloud modified time for next sync. | `cfb-download` |
| **SecondPassAuditTests.cs** |  |  |
| `ProxyRules_LoadSkipsNullEntries` | Verifies that proxy rules load skips null entries. | `cfb-accounts` |
| `Backup_InvalidProxyRuleDoesNotChangeSettings` | Verifies that backup invalid proxy rule does not change settings. | `cfb-accounts` |
| `Backup_DecryptRejectsInvalidPayloadBeforeApply` | Verifies that backup decrypt rejects invalid payload before apply. | `cfb-accounts` |
| `AccountStore_NullEncryptedSecretDoesNotCrashLoading` | Verifies that account store null encrypted secret does not crash loading. | `cfb-accounts` |
| `Backup_DecryptRejectsInvalidGlobalNetworkConfiguration` | Verifies that backup decrypt rejects invalid global network configuration. | `cfb-accounts` |
| `DownloadTargets_AllowIndependentPaths` | Verifies that download targets allow independent paths. | `cfb-download` |
| `DownloadTargets_RejectOverlapsRegardlessOfOrder` | Verifies that download targets reject overlaps regardless of order. | `cfb-download` |
| `AccountStore_NullOptionalFieldsAreNormalized` | Verifies that account store null optional fields are normalized. | `cfb-accounts` |
| `ChecksumManifest_InvalidPathDoesNotHideValidEntries` | Verifies that checksum manifest invalid path does not hide valid entries. | `cfb-net` |
| `SafePath_ProtectsAdditionalWindowsDeviceNames` | Verifies that safe path protects additional windows device names. | `cfb-download` |
| **SegmentResumeAuditTests.cs** |  |  |
| `RangeDownload_RejectsNonByteRangeUnits` | Verifies that range download rejects non byte range units. | `cfb-download` |
| `RangeDownload_DoesNotTreatPartialContentMd5AsWholeFileDigest` | Verifies that range download does not treat partial content md5 as whole file digest. | `cfb-download` |
| `Resume_DoesNotReuseOldBlocksWithoutStrongRepresentationValidator` | Verifies that resume does not reuse old blocks without strong representation validator. | `cfb-download` |
| `Resume_ReusesBlocksWhenStrongEtagStillMatches` | Verifies that resume reuses blocks when strong etag still matches. | `cfb-download` |
| `Resume_ChangedStrongEtagReplacesOldBlocks` | Verifies that resume changed strong etag replaces old blocks. | `cfb-download` |
| `Resume_WeakEtagWithLastModifiedUsesDateValidator` | Verifies that resume weak etag with last modified uses date validator. | `cfb-download` |
| `RangeDownload_StillValidatesWholeRepresentationDigest` | Verifies that range download still validates whole representation digest. | `cfb-download` |
| **SeventhPassAuditTests.cs** |  |  |
| `History_FailedInitialWriteDoesNotPublishEntriesInMemory` | Verifies that history failed initial write does not publish entries in memory. | `cfb-download` |
| `History_FailedUpdateKeepsPreviouslyPersistedEntry` | Verifies that history failed update keeps previously persisted entry. | `cfb-download` |
| `History_FailedClearCompletedKeepsPreviousView` | Verifies that history failed clear completed keeps previous view. | `cfb-download` |
| `Checksum_FailedInitialWriteDoesNotPublishAnUnstoredBaseline` | Verifies that checksum failed initial write does not publish an unstored baseline. | `cfb-accounts` |
| `Checksum_FailedReplacementKeepsPreviousBaseline` | Verifies that checksum failed replacement keeps previous baseline. | `cfb-accounts` |
| `SavedFolderCache_RejectsInjectedLocalFolderSubtype` | Verifies that saved folder cache rejects injected local folder subtype. | `cfb-model` |
| `SavedFolderCache_RoundTripsExistingNestedTree` | Verifies that saved folder cache round trips existing nested tree. | `cfb-model` |
| `SavedFolderCache_RejectsMissingCollections` | Verifies that saved folder cache rejects missing collections. | `cfb-model` |
| `SavedFolderCache_RejectsNullChild` | Verifies that saved folder cache rejects null child. | `cfb-model` |
| `SavedFolderCache_FailedWritePreservesPreviousFile` | Verifies that saved folder cache failed write preserves previous file. | `cfb-model` |
| `SavedFolderLoad_InvalidCacheKeepsCurrentModel` | Verifies that saved folder load invalid cache keeps current model. | `cfb-model` |
| `SavedFolderLoad_ValidCacheReplacesTree` | Verifies that saved folder load valid cache replaces tree. | `cfb-model` |
| `AccountStore_FailedWriteDoesNotChangeCallerProfile` | Verifies that account store failed write does not change caller profile. | `cfb-accounts` |
| `LocalScan_SkipsAFileRemovedAfterEnumeration` | Verifies that local scan skips a file removed after enumeration. | `cfb-model` |
| `LocalScan_CountsAvailableFileOnlyOnce` | Verifies that local scan counts available file only once. | `cfb-model` |
| `MegaSession_StoredTypeMetadataCannotInstantiateASubclass` | Verifies that mega session stored type metadata cannot instantiate a subclass. | `mega-client` |
| `MegaSession_LegacyTokenRemainsReadable` | Verifies that mega session legacy token remains readable. | `mega-client` |
| `MegaSession_IncompleteTokenIsRejectedBeforeLogin` | Verifies that mega session incomplete token is rejected before login. | `mega-client` |
| `RenamePreviewAndDownloadResolveTheSameTarget` | Verifies that rename preview and download resolve the same target. | `cfb-model` |
| **ShareCredentialAuditTests.cs** |  |  |
| `SavedShareCredentials_AreEncryptedAtRestAndRoundTrip` | Verifies that saved share credentials are encrypted at rest and round trip. | `cfb-accounts` |
| `SavedShareCredentials_AreScopedToAuthority` | Verifies that saved share credentials are scoped to authority. | `cfb-accounts` |
| `LegacyUnscopedCredentials_AreNotAutomaticallySentToAnotherHost` | Verifies that legacy unscoped credentials are not automatically sent to another host. | `cfb-accounts` |
| `SavedShareCredentials_IgnoreNullValues` | Verifies that saved share credentials ignore null values. | `cfb-accounts` |
| `SavedShareCredentials_PreserveSameAuthorityAndShareIdentity` | Verifies that saved share credentials preserve same authority and share identity. | `cfb-accounts` |
| `PortableCache_EncryptsForTheCurrentUserAfterRestore` | Verifies that portable cache encrypts for the current user after restore. | `cfb-accounts` |
| `SavedShareCredentials_RejectTamperedCiphertext` | Verifies that saved share credentials reject tampered ciphertext. | `cfb-accounts` |
| `BackupCapture_ExportsPortableCacheInsideEncryptedBackup` | Verifies that backup capture exports portable cache inside encrypted backup. | `cfb-accounts` |
| `BackupApply_InvalidCacheIsRejectedBeforeChangingSettings` | Verifies that backup apply invalid cache is rejected before changing settings. | `cfb-accounts` |
| **SixthPassAuditTests.cs** |  |  |
| `ExternalProcess_CancelWhileWritingInputStopsOwnedChild` | Verifies that external process cancel while writing input stops owned child. | `cfb-download` |
| `ExternalProcess_AlreadyCancelledDoesNotLaunchChild` | Verifies that external process already cancelled does not launch child. | `cfb-download` |
| `ExternalProcess_SuccessAndNonzeroExitAreHandled` | Verifies that external process success and nonzero exit are handled. | `cfb-download` |
| `LocalFolder_DefaultInstanceHasUsableEmptyCollections` | Verifies that local folder default instance has usable empty collections. | `cfb-model` |
| `BandwidthLimiter_PreCancelledCallDoesNotReserveBandwidth` | Verifies that bandwidth limiter pre cancelled call does not reserve bandwidth. | `cfb-net` |
| `BandwidthLimiter_CancelledWaitDoesNotDelayFollowingTransfers` | Verifies that bandwidth limiter cancelled wait does not delay following transfers. | `cfb-net` |
| `BandwidthLimiter_ActiveTransfersStillRespectAggregateLimit` | Verifies that bandwidth limiter active transfers still respect aggregate limit. | `cfb-net` |
| `ExternalProcess_CancelWhileWaitingForExitStopsOwnedChild` | Verifies that external process cancel while waiting for exit stops owned child. | `cfb-download` |
| `ExternalProcess_InputIsWrittenAndClosedForNormalCompletion` | Verifies that external process input is written and closed for normal completion. | `cfb-download` |
| `BandwidthLimiter_OverflowCannotSilentlyDisableLimit` | Verifies that bandwidth limiter overflow cannot silently disable limit. | `cfb-net` |
| `ZipExtraction_RejectsExistingJunctionBeforeWritingOutside` | Verifies that zip extraction rejects existing junction before writing outside. | `cfb-download` |
| `ZipExtraction_RejectsAlternateDataStreams` | Verifies that zip extraction rejects alternate data streams. | `cfb-download` |
| **SyncPlanTests.cs** |  |  |
| `BuildSyncPlan_DistinguishesMissingMatchingAndDifferentSize` | Verifies that build sync plan distinguishes missing matching and different size. | `cfb-model` |
| `BuildSyncPlan_EmptyFilesWithMatchingSizeAreUpToDate` | Verifies that build sync plan empty files with matching size are up to date. | `cfb-model` |
| `BuildSyncPlan_UnknownRemoteSizeDoesNotForceFalseMismatch` | Verifies that build sync plan unknown remote size does not force false mismatch. | `cfb-model` |
| `SyncPlanItem_UsesSanitizedRenameForCollisionChecksAndDownload` | Verifies that sync plan item uses sanitized rename for collision checks and download. | `cfb-model` |
| **TenthPassAuditTests.cs** |  |  |
| `PublicProviders_RejectNonHttpAndRelativeUris` | Verifies that public providers reject non http and relative uris. | `cfb-providers` |
| `PublicMetadata_DoesNotTreatNonFileResponsesAsKnownSize` | Verifies that public metadata does not treat non file responses as known size. | `cfb-providers` |
| `PublicMetadata_DoesNotUseHtmlChallengeSizeOrRedirectAsFileIdentity` | Verifies that public metadata does not use html challenge size or redirect as file identity. | `cfb-providers` |
| `PublicMetadata_StillAcceptsHtmlFilesAndEmptyFiles` | Verifies that public metadata still accepts html files and empty files. | `cfb-providers` |
| `RemoteChecksum_IgnoresHashesWithInvalidByteLength` | Verifies that remote checksum ignores hashes with invalid byte length. | `cfb-net` |
| `RemoteChecksum_PrefersValidSha256RegardlessOfHeaderOrder` | Verifies that remote checksum prefers valid sha256 regardless of header order. | `cfb-net` |
| `Dns_CancelledLookupDoesNotSucceedThroughFastPaths` | Verifies that dns cancelled lookup does not succeed through fast paths. | `cfb-net` |
| `SyncPlan_CancelledEmptySelectionStillReportsCancellation` | Verifies that sync plan cancelled empty selection still reports cancellation. | `cfb-model` |
| `SyncPreview_ResetPreservesSuggestedRenameAndValidationDoesNotMutatePlan` | Verifies that sync preview reset preserves suggested rename and validation does not mutate plan. | `cfb-model` |
| `Accounts_UpsertingAnActiveProfileWithoutAutoActivationKeepsOneActiveAccount` | Verifies that accounts upserting an active profile without auto activation keeps one active account. | `cfb-accounts` |
| `WebDavSharedListing_UsesRequestedPathAndUtf8Password` | Verifies that web dav shared listing uses requested path and utf8 password. | `webdav-client` |
| `WebDavSharedListing_DoesNotSendCredentialsWhenRedirectedServerChallenges` | Verifies that web dav shared listing does not send credentials when redirected server challenges. | `webdav-client` |
| `BrowserCookieContainer_RespectsSecureDomainAndPath` | Verifies that browser cookie container respects secure domain and path. | `cfb-net` |
| `WebDavCookieContainer_ScopesCookiesAcrossRedirects` | Verifies that web dav cookie container scopes cookies across redirects. | `webdav-client` |
| `WebDavSharedListing_ExcludesTheRequestedParentCollection` | Verifies that web dav shared listing excludes the requested parent collection. | `webdav-client` |
| **ThirdPassAuditTests.cs** |  |  |
| `AutomaticRoute_ContinuesAfterUnavailableResolver` | Verifies that automatic route continues after unavailable resolver. | `cfb-net` |
| `AutomaticRoute_CompatibilityFlagKeepsAutomaticScoringAfterCooldown` | Verifies that automatic route compatibility flag keeps automatic scoring after cooldown. | `cfb-net` |
| `ArchiveRepair_DoesNotChooseUnrelatedPar2` | Verifies that archive repair does not choose unrelated par2. | `cfb-download` |
| `ArchiveExtraction_AcceptsEntryForExtractionRoot` | Verifies that archive extraction accepts entry for extraction root. | `cfb-download` |
| `ArchiveRepair_SelectsMatchingBaseOrVolume` | Verifies that archive repair selects matching base or volume. | `cfb-download` |
| `AutomaticRoute_UserCancellationDoesNotTryAnotherProvider` | Verifies that automatic route user cancellation does not try another provider. | `cfb-net` |
| `WebIndex_UnknownSizeUnitsRemainUnknown` | Verifies that web index unknown size units remain unknown. | `cfb-providers` |
| `WebIndex_RootPathComparisonPreservesRemoteCase` | Verifies that web index root path comparison preserves remote case. | `cfb-providers` |
| `WebIndex_LoadsFoldersDifferingOnlyByCase` | Verifies that web index loads folders differing only by case. | `cfb-providers` |
| **UiWorkflowAuditTests.cs** |  |  |
| `SyncResults_ToggleFlatViewPreservesRootFileSelection` | Verifies that sync results toggle flat view preserves root file selection. | `app/` |
| `SyncResults_RootSizeCountsEverySelectedFileExactlyOnce` | Verifies that sync results root size counts every selected file exactly once. | `app/` |
| `SyncResults_PartialSelectionSupportsFoldersWithoutProviderTreeMetadata` | Verifies that sync results partial selection supports folders without provider tree metadata. | `app/` |
| `OctoberAudit_SyncResultsDoNotReuseShareCredentialsForGenericDownloads` | Verifies that october audit sync results do not reuse share credentials for generic downloads. | `app/` |
| `OctoberAudit_MainTreeDisplaysLiteralCloudNames` | Verifies that october audit main tree displays literal cloud names. | `app/` |
| `OctoberAudit_MainTreeDisplaysLiteralLocalNames` | Verifies that october audit main tree displays literal local names. | `app/` |
| **UtilityTests.cs** |  |  |
| `SafeDownloadPath_RejectsParentTraversal` | Verifies that safe download path rejects parent traversal. | `cfb-download` |
| `SafeDownloadPath_NormalizesReservedWindowsName` | Verifies that safe download path normalizes reserved windows name. | `cfb-download` |
| `ApplyFileNameOverride_PreservesCloudDirectory` | Verifies that apply file name override preserves cloud directory. | `cfb-download` |
