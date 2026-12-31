import type { AppLanguage } from "../types/kino";

export interface Translations {
  nav: {
    mainAria: string;
    sectionsAria: string;
    home: string;
    history: string;
    settings: string;
    expandSidebar: string;
    collapseSidebar: string;
    updateAvailable: string;
    updateAvailableTooltip: string;
    openGithub: string;
    openReleaseNotes: string;
    devVersion: string;
  };
  home: {
    ariaHome: string;
    ariaDownloads: string;
    heroTitles: readonly string[];
    inProgress: string;
    completed: string;
    hideCompleted: string;
  };
  input: {
    placeholderIdle: string;
    placeholderSingleLocal: (fmt: string) => string;
    placeholderMultiLocal: (count: number) => string;
    inputTitle: string;
    inputAria: string;
    addFileTitleIdle: string;
    addFileTitleMore: string;
    addFileAria: string;
    dropInlineHint: string;
    dropGlobalTitle: string;
    sendDownload: string;
    sendConvertSingle: (fmt: string) => string;
    sendConvertMulti: (count: number) => string;
    sendProbing: string;
    sendProbingFiles: string;
    sendWaiting: string;
    sendAriaDownload: string;
    sendAriaConvert: string;
    clearSelection: string;
    clearLinkAria: string;
    removeFileAria: string;
    removeAllFiles: string;
    removeFileTooltip: (name: string) => string;
    multiSelectedCount: (count: number) => string;
    selectedFilesAria: string;
    episodesCount: (count: number) => string;
    episodesSelectedCount: (selected: number, total: number) => string;
    episodeLabel: (num: string) => string;
    selectAllEpisodes: string;
    deselectAllEpisodes: string;
    downloadEpisodeTitle: (num: string) => string;
    downloadSelectedEpisodes: (count: number) => string;
    episodeQueuedLabel: string;
    episodesListAria: string;
    seasonsCount: (count: number) => string;
    seasonTabLabel: (num: number) => string;
    seasonsTabsAria: string;
    selectSeasonAll: (num: number) => string;
    deselectSeasonAll: (num: number) => string;
    selectEntireSeries: string;
    clearAllEpisodes: string;
    episodesMultiSeasonSelected: (eps: number, seasons: number) => string;
    serverPickerLabel: string;
    serverPickerAria: (epCode: string) => string;
    serverLoading: string;
    serverUnavailable: string;
    serverDirectBadge: string;
    serverEmbedBadge: string;
    serverApplyPreset: string;
    serverPresetBestDirect: string;
    serverLangAll: string;
    movieServersHeading: string;
    playlistQueuedHeading: (count: number) => string;
    playlistSummary: (done: number, total: number, active: number, queued: number) => string;
    playlistCancelAll: string;
    playlistShowQueue: string;
    playlistHideQueue: string;
    playlistWaitingLabel: string;
    playlistConcurrencyHint: string;
    ytPlaylistVideosCount: (count: number) => string;
    ytPlaylistSelectedCount: (selected: number, total: number) => string;
    ytPlaylistSelectAll: string;
    ytPlaylistSelectFiltered: string;
    ytPlaylistCurrentOnly: string;
    ytPlaylistCurrentBadge: string;
    ytPlaylistSearchPlaceholder: string;
    ytPlaylistSearchAria: string;
    ytPlaylistClearSearchAria: string;
    ytPlaylistNoMatches: string;
    ytPlaylistListAria: string;
    ytPlaylistDownloadSelected: (count: number) => string;
    ytPlaylistDownloadOneTitle: (title: string) => string;
    ytPlaylistCappedHint: (loaded: number, total: number) => string;
    retryLinkTitle: string;
    retry: string;
    clearErrorAria: string;
    probeProgressAria: string;
    audioLabel: string;
    losslessLabel: string;
    maxLabel: string;
    maxFpsLabel: string;
    originalLabel: string;
    originalFastLabel: string;
    hdLabel: string;
    videoGroup: string;
    audioGroup: string;
    videoQualityGroup: string;
    fpsGroup: string;
    audioBitrateGroup: string;
    resolutionGroup: string;
    destinationGroup: string;
    destDownPlus: string;
    destSource: string;
    destTitle: string;
    qualityTitleAvailable: (list: string) => string;
    qualityTitleDefault: string;
    fpsTitleAvailable: (list: string) => string;
    fpsTitleDefault: string;
    audioBackToVideoTitle: string;
    audioBackToVideoConvertTitle: string;
    audioBitrateTitle: string;
    formatTitle: string;
    targetFormatTitle: string;
    resolutionTitle: string;
    clipboardEmptyTitle: string;
    clipboardEmptyMsg: string;
    clipboardDeniedTitle: string;
    clipboardDeniedMsg: string;
    mediaFallback: string;
  };
  linkErrors: {
    forbiddenTitle: string;
    forbiddenMsg: string;
    privateTitle: string;
    privateMsg: string;
    notFoundTitle: string;
    notFoundMsg: string;
    unsupportedTitle: string;
    unsupportedMsg: string;
    networkTitle: string;
    networkMsg: string;
    ytdlpMissingTitle: string;
    ytdlpMissingMsg: string;
    invalidTitle: string;
    invalidMsg: string;
    genericTitle: string;
    genericFallback: string;
  };
  card: {
    doneAlt: string;
    remove: string;
    removeTitle: string;
    cancel: string;
    cancelTitle: string;
    retry: string;
    delete: string;
    openFile: string;
    openFolder: string;
    actionsFor: (title: string) => string;
    progressFor: (title: string) => string;
    cancelledFallback: string;
    audioBadge: string;
    mediaBadge: string;
    converterSource: string;
    sourcePrefix: (label: string) => string;
  };
  history: {
    aria: string;
    title: string;
    emptySubtitle: string;
    countSubtitle: (count: number) => string;
    clearHistory: string;
    filterAria: string;
    filterAll: (count: number) => string;
    filterVideo: string;
    filterAudio: string;
    emptyTitle: string;
    emptyDesc: string;
    emptyCta: string;
  };
  settings: {
    aria: string;
    title: string;
    saved: string;
    languageTitle: string;
    languageDesc: string;
    languageLabel: string;
    accessibilityTitle: string;
    accessibilityDesc: string;
    reducedAnimationsAria: string;
    outputFolderTitle: string;
    browse: string;
    open: string;
    resetDefault: string;
    resetDefaultTitle: string;
    defaultFormatsTitle: string;
    videoFormat: string;
    videoQuality: string;
    fps: string;
    audioFormat: string;
    audioBitrate: string;
    perfTitle: string;
    perfDesc: (cpus: number) => string;
    multithreadingAria: string;
    threads: string;
    threadsValue: (n: number) => string;
    concurrent: string;
    concurrentMax: (n: number) => string;
    concurrentAria: (n: number) => string;
    cookiesLabel: string;
    cookiesNone: string;
    clearCache: string;
    updatesTitle: string;
    checkAllUpdates: string;
    checking: string;
    versionAvailable: (v: string) => string;
    versionAvailableShort: (v: string) => string;
    upToDate: string;
    missing: string;
    install: string;
    installing: string;
    update: string;
    updating: string;
    installDeno: string;
    jsEngine: (name: string) => string;
    appUpdateProgressAria: string;
    noPublishedRelease: string;
  };
  setup: {
    readyTitle: string;
    prepTitle: string;
    readySubtitle: string;
    missingSubtitle: (count: number) => string;
    ytdlpDesc: string;
    ffmpegDesc: string;
    denoName: string;
    denoInstalledName: (name: string) => string;
    denoDesc: string;
    installed: string;
    installedVersion: (v: string) => string;
    installingBadge: string;
    toInstallBadge: string;
    finishedStep: string;
    stepLabel: (step: number, total: number, tool: string | null) => string;
    progressAria: string;
    continueBtn: string;
    laterBtn: string;
    installingBtn: string;
    retryBtn: string;
    installOneBtn: string;
    installAllBtn: string;
  };
  updateBanner: {
    availableTitle: (version: string) => string;
    installingPhase: string;
    downloadingPct: (pct: number) => string;
    downloadingGeneric: string;
    defaultNotes: string;
    closeAria: string;
    later: string;
    retry: string;
    updateNow: string;
    progressAria: string;
  };
  toasts: {
    closeAria: string;
    closeTitle: string;
    initErrorTitle: string;
    openFileErrorTitle: string;
    openFolderErrorTitle: string;
    skippedFilesTitle: string;
    skippedFilesMsg: (count: number) => string;
    unsupportedFileTitle: string;
    pickErrorTitle: string;
    convertErrorTitle: string;
    demoPdfErrorTitle: string;
    demoPdfErrorMsg: string;
  };
  dialogs: {
    pickOutputFolder: string;
    pickMediaFiles: string;
    mediaFilterName: string;
  };
}

function ruPlural(n: number, one: string, few: string, many: string): string {
  const abs = Math.abs(n) % 100;
  const last = abs % 10;
  if (abs > 10 && abs < 20) return many;
  if (last === 1) return one;
  if (last >= 2 && last <= 4) return few;
  return many;
}

const FR: Translations = {
  nav: {
    mainAria: "Navigation principale",
    sectionsAria: "Sections",
    home: "Accueil",
    history: "Historique",
    settings: "Paramètres",
    expandSidebar: "Déplier le menu",
    collapseSidebar: "Réduire le menu",
    updateAvailable: "Mise à jour",
    updateAvailableTooltip: "Mise à jour disponible pour DOWN+, yt-dlp ou FFmpeg",
    openGithub: "Ouvrir le dépôt GitHub DOWN+",
    openReleaseNotes: "Voir les nouveautés de cette version",
    devVersion: "v27.0.0-beta.2",
  },
  home: {
    ariaHome: "Accueil DOWN+",
    ariaDownloads: "Téléchargements en cours",
    heroTitles: [
      "Une vidéo vous donne envie ?",
      "Une pépite à mettre de côté ?",
      "Un coup de cœur à garder ?",
      "Une musique à garder sous la main ?",
      "On télécharge quoi aujourd’hui ?",
      "Qu’est-ce qu’on enregistre ?",
      "Un lien en tête ?",
      "Un fichier à convertir ?",
    ],
    inProgress: "En cours",
    completed: "Terminé(s)",
    hideCompleted: "Masquer les terminés",
  },
  input: {
    placeholderIdle: "Coller un lien ou déposer un média ici (clic droit pour coller).",
    placeholderSingleLocal: (fmt) =>
      `Prêt à convertir en ${fmt} — cliquez sur + pour ajouter d'autres fichiers.`,
    placeholderMultiLocal: (count) =>
      `${count} fichiers prêts à convertir — cliquez sur + pour en ajouter.`,
    inputTitle: "Clic droit pour coller un lien, ou déposez un média à convertir",
    inputAria: "Lien YouTube, HLS, M3U8 ou fichier média local",
    addFileTitleIdle: "Sélectionner un fichier vidéo ou audio à convertir",
    addFileTitleMore: "Ajouter d'autres fichiers média à convertir",
    addFileAria: "Sélectionner des fichiers média à convertir",
    dropInlineHint: "Déposez votre média ici pour le convertir",
    dropGlobalTitle: "Déposez votre média pour le convertir",
    sendDownload: "Lancer le téléchargement",
    sendConvertSingle: (fmt) => `Convertir en ${fmt}`,
    sendConvertMulti: (count) => `Convertir ${count} fichiers`,
    sendProbing: "Préchargement des métadonnées en cours...",
    sendProbingFiles: "Analyse des fichiers en cours...",
    sendWaiting: "En attente d'un lien ou d'un fichier média",
    sendAriaDownload: "Lancer le téléchargement",
    sendAriaConvert: "Lancer la conversion",
    clearSelection: "Effacer la sélection",
    clearLinkAria: "Effacer le lien",
    removeFileAria: "Retirer le fichier",
    removeAllFiles: "Tout retirer",
    removeFileTooltip: (name) => `Retirer ${name}`,
    multiSelectedCount: (count) => `${count} médias sélectionnés`,
    selectedFilesAria: "Fichiers sélectionnés",
    episodesCount: (count) => (count > 1 ? `${count} épisodes` : `${count} épisode`),
    episodesSelectedCount: (selected, total) => `${selected} / ${total} sélectionnés`,
    episodeLabel: (num) => `Épisode ${num}`,
    selectAllEpisodes: "Tout sélectionner",
    deselectAllEpisodes: "Tout désélectionner",
    downloadEpisodeTitle: (num) => `Télécharger l'épisode ${num}`,
    downloadSelectedEpisodes: (count) =>
      count > 1 ? `Télécharger ${count} épisodes` : `Télécharger ${count} épisode`,
    episodeQueuedLabel: "En file",
    episodesListAria: "Épisodes disponibles",
    seasonsCount: (count) => (count > 1 ? `${count} saisons` : `${count} saison`),
    seasonTabLabel: (num) => `Saison ${num}`,
    seasonsTabsAria: "Saisons disponibles",
    selectSeasonAll: (num) => `Toute la S${num}`,
    deselectSeasonAll: (num) => `Décocher S${num}`,
    selectEntireSeries: "Toute la série",
    clearAllEpisodes: "Tout décocher",
    episodesMultiSeasonSelected: (eps, seasons) =>
      seasons > 1
        ? `${eps} épisodes sélectionnés (${seasons} saisons)`
        : eps > 1
          ? `${eps} épisodes sélectionnés`
          : `${eps} épisode sélectionné`,
    serverPickerLabel: "Lecteur",
    serverPickerAria: (epCode) => `Choisir le lecteur pour ${epCode}`,
    serverLoading: "Chargement…",
    serverUnavailable: "Aucun lecteur",
    serverDirectBadge: "Direct",
    serverEmbedBadge: "Embed",
    serverApplyPreset: "Lecteur par défaut",
    serverPresetBestDirect: "Auto (meilleur direct)",
    serverLangAll: "Toutes",
    movieServersHeading: "Lecteur",
    playlistQueuedHeading: (count) =>
      count > 1 ? `File d’attente (${count})` : `File d’attente (${count})`,
    playlistSummary: (done, total, active, queued) => {
      const parts = [`${done}/${total} terminé${done > 1 ? "s" : ""}`];
      if (active > 0) parts.push(`${active} en cours`);
      if (queued > 0) parts.push(`${queued} en attente`);
      return parts.join(" • ");
    },
    playlistCancelAll: "Tout annuler",
    playlistShowQueue: "Voir la file",
    playlistHideQueue: "Réduire",
    playlistWaitingLabel: "En attente",
    playlistConcurrencyHint: "Séquentiel · 1 à 1",
    ytPlaylistVideosCount: (count) => (count > 1 ? `${count} vidéos` : `${count} vidéo`),
    ytPlaylistSelectedCount: (selected, total) => `${selected} / ${total} sélectionnées`,
    ytPlaylistSelectAll: "Tout sélectionner",
    ytPlaylistSelectFiltered: "Tout sélectionner (filtre)",
    ytPlaylistCurrentOnly: "Cette vidéo uniquement",
    ytPlaylistCurrentBadge: "Lien",
    ytPlaylistSearchPlaceholder: "Filtrer les vidéos…",
    ytPlaylistSearchAria: "Filtrer les vidéos de la playlist",
    ytPlaylistClearSearchAria: "Effacer le filtre",
    ytPlaylistNoMatches: "Aucune vidéo ne correspond à ce filtre.",
    ytPlaylistListAria: "Vidéos de la playlist YouTube",
    ytPlaylistDownloadSelected: (count) =>
      count > 1 ? `Télécharger ${count} vidéos` : `Télécharger ${count} vidéo`,
    ytPlaylistDownloadOneTitle: (title) => `Télécharger « ${title} »`,
    ytPlaylistCappedHint: (loaded, total) => `${loaded} premières affichées sur ${total}`,
    retryLinkTitle: "Réessayer d'analyser ce lien",
    retry: "Réessayer",
    clearErrorAria: "Effacer l'erreur et le lien",
    probeProgressAria: "Analyse du média en cours",
    audioLabel: "Audio",
    losslessLabel: "Lossless",
    maxLabel: "Max",
    maxFpsLabel: "Max IPS",
    originalLabel: "Originale",
    originalFastLabel: "Originale (rapide)",
    hdLabel: "1080p (HD)",
    videoGroup: "Vidéo",
    audioGroup: "Musique / Audio",
    videoQualityGroup: "Qualité vidéo",
    fpsGroup: "Images / seconde",
    audioBitrateGroup: "Débit audio",
    resolutionGroup: "Résolution",
    destinationGroup: "Destination",
    destDownPlus: "Dossier DOWN+",
    destSource: "Dossier source",
    destTitle: "Choisir où enregistrer le fichier converti",
    qualityTitleAvailable: (list) => `Résolutions disponibles pour ce média (${list})`,
    qualityTitleDefault: "Choisir la résolution vidéo",
    fpsTitleAvailable: (list) => `Fréquences disponibles (${list})`,
    fpsTitleDefault: "Choisir la fréquence d'images",
    audioBackToVideoTitle: "Revenir en mode Vidéo",
    audioBackToVideoConvertTitle: "Revenir en conversion Vidéo",
    audioBitrateTitle: "Choisir le débit audio",
    formatTitle: "Choisir le format vidéo ou audio",
    targetFormatTitle: "Choisir le format de conversion cible",
    resolutionTitle: "Choisir la résolution de sortie",
    clipboardEmptyTitle: "Presse-papiers vide",
    clipboardEmptyMsg: "Aucun lien trouvé dans le presse-papiers.",
    clipboardDeniedTitle: "Accès presse-papiers",
    clipboardDeniedMsg: "Utilisez Ctrl+V dans le champ pour coller votre lien.",
    mediaFallback: "MÉDIA",
  },
  linkErrors: {
    forbiddenTitle: "Accès refusé (403)",
    forbiddenMsg: "Activez les cookies navigateur ou mettez à jour yt-dlp dans Paramètres.",
    privateTitle: "Contenu privé ou restreint",
    privateMsg: "Ce média nécessite une connexion — activez les cookies navigateur.",
    notFoundTitle: "Média introuvable",
    notFoundMsg: "Cette vidéo a été supprimée, rendue privée ou le lien est incorrect.",
    unsupportedTitle: "Lien non pris en charge",
    unsupportedMsg: "Aucun flux vidéo ou audio téléchargeable n'a été détecté sur ce lien.",
    networkTitle: "Site inaccessible",
    networkMsg: "Impossible de joindre le serveur. Vérifiez le lien ou votre connexion.",
    ytdlpMissingTitle: "yt-dlp manquant",
    ytdlpMissingMsg: "Installez yt-dlp en un clic depuis Paramètres → Mises à jour.",
    invalidTitle: "Lien invalide",
    invalidMsg: "Le lien doit commencer par https:// ou http://.",
    genericTitle: "Impossible de charger ce lien",
    genericFallback: "Vérifiez le lien saisi.",
  },
  card: {
    doneAlt: "Terminé",
    remove: "Retirer",
    removeTitle: "Retirer de la liste",
    cancel: "Annuler",
    cancelTitle: "Annuler le téléchargement",
    retry: "Réessayer",
    delete: "Supprimer",
    openFile: "Ouvrir le fichier",
    openFolder: "Ouvrir le dossier",
    actionsFor: (title) => `Actions pour ${title}`,
    progressFor: (title) => `Progression de ${title}`,
    cancelledFallback: "Téléchargement annulé",
    audioBadge: "AUDIO",
    mediaBadge: "MÉDIA",
    converterSource: "Convertisseur",
    sourcePrefix: (label) => `Source : ${label}`,
  },
  history: {
    aria: "Historique",
    title: "Historique",
    emptySubtitle: "Aucun média téléchargé pour le moment.",
    countSubtitle: (count) =>
      count === 1
        ? "1 média enregistré dans votre historique."
        : `${count} médias enregistrés dans votre historique.`,
    clearHistory: "Effacer l’historique",
    filterAria: "Filtrer l’historique",
    filterAll: (count) => `Tous (${count})`,
    filterVideo: "Vidéos",
    filterAudio: "Audio",
    emptyTitle: "Votre historique est vide",
    emptyDesc:
      "Les vidéos et musiques que vous téléchargez depuis l’accueil apparaîtront ici pour un accès rapide.",
    emptyCta: "Télécharger un média",
  },
  settings: {
    aria: "Paramètres",
    title: "Paramètres",
    saved: "Enregistré",
    languageTitle: "Langue",
    languageDesc: "Choisissez la langue d’affichage de l’interface DOWN+.",
    languageLabel: "Langue de l’interface",
    accessibilityTitle: "Accessibilité",
    accessibilityDesc:
      "Désactive l’animation et le suivi du curseur sur le fond d’accueil pour réduire l’utilisation RAM et GPU.",
    reducedAnimationsAria: "Réduire les animations",
    outputFolderTitle: "Dossier de sortie",
    browse: "Parcourir",
    open: "Ouvrir",
    resetDefault: "Par défaut",
    resetDefaultTitle: "Réinitialiser vers le dossier Téléchargements",
    defaultFormatsTitle: "Formats de sortie par défaut",
    videoFormat: "Format vidéo",
    videoQuality: "Qualité vidéo",
    fps: "Images / seconde",
    audioFormat: "Format audio",
    audioBitrate: "Débit audio",
    perfTitle: "Performances & YouTube",
    perfDesc: (cpus) =>
      `Multi-threading (${cpus} cœurs détectés), téléchargements simultanés et cookies navigateur.`,
    multithreadingAria: "Activer le multi-threading",
    threads: "Threads",
    threadsValue: (n) => `${n} threads`,
    concurrent: "Simultanés",
    concurrentMax: (n) => `${n} max`,
    concurrentAria: (n) => `${n} téléchargements simultanés`,
    cookiesLabel: "Cookies navigateur (anti-403)",
    cookiesNone: "Aucun",
    clearCache: "Vider le cache yt-dlp",
    updatesTitle: "Mises à jour & moteurs",
    checkAllUpdates: "Vérifier les mises à jour",
    checking: "Vérification…",
    versionAvailable: (v) => `v${v} disponible`,
    versionAvailableShort: (v) => `v${v} dispo`,
    upToDate: "À jour",
    missing: "Introuvable",
    install: "Installer",
    installing: "Installation…",
    update: "Mettre à jour",
    updating: "Mise à jour…",
    installDeno: "Installer Deno",
    jsEngine: (name) => `Moteur JS (${name})`,
    appUpdateProgressAria: "Téléchargement de la mise à jour DOWN+",
    noPublishedRelease: "Aucune release publiée sur GitHub pour le moment.",
  },
  setup: {
    readyTitle: "DOWN+ est prêt",
    prepTitle: "Préparation de DOWN+",
    readySubtitle: "Tous les moteurs sont installés et opérationnels.",
    missingSubtitle: (count) =>
      count === 1
        ? "1 moteur requis manque sur cet ordinateur. Installez-le en un clic dans le dossier local de DOWN+ (aucun droit administrateur requis)."
        : `${count} moteurs requis manquent sur cet ordinateur. Installez-les automatiquement en un clic dans le dossier local de DOWN+ (aucun droit administrateur requis).`,
    ytdlpDesc: "Téléchargement YouTube, HLS/M3U8 et 1 000+ plateformes",
    ffmpegDesc: "Fusion vidéo HD/4K et conversion audio MP3 / FLAC / WAV",
    denoName: "Deno (Moteur JS YouTube)",
    denoInstalledName: (name) => `Moteur JS (${name})`,
    denoDesc: "Résolution automatique YouTube anti-erreur 403",
    installed: "Installé",
    installedVersion: (v) => `Installé • v${v}`,
    installingBadge: "Installation…",
    toInstallBadge: "À installer",
    finishedStep: "Installation terminée avec succès",
    stepLabel: (step, total, tool) => `Étape ${step} / ${total}${tool ? ` — ${tool}` : ""}`,
    progressAria: "Progression de l’installation des moteurs",
    continueBtn: "Continuer",
    laterBtn: "Plus tard",
    installingBtn: "Installation en cours…",
    retryBtn: "Réessayer l’installation",
    installOneBtn: "Installer en 1 clic",
    installAllBtn: "Tout installer en 1 clic",
  },
  updateBanner: {
    availableTitle: (v) => `DOWN+ v${v} disponible`,
    installingPhase: "Installation et redémarrage…",
    downloadingPct: (pct) => `Téléchargement : ${pct}%`,
    downloadingGeneric: "Téléchargement de la mise à jour…",
    defaultNotes: "Une nouvelle version de DOWN+ est disponible.",
    closeAria: "Fermer la notification de mise à jour",
    later: "Plus tard",
    retry: "Réessayer",
    updateNow: "Mettre à jour",
    progressAria: "Progression de la mise à jour DOWN+",
  },
  toasts: {
    closeAria: "Fermer la notification",
    closeTitle: "Fermer",
    initErrorTitle: "Erreur d’initialisation",
    openFileErrorTitle: "Impossible d’ouvrir le fichier",
    openFolderErrorTitle: "Impossible d’ouvrir le dossier",
    skippedFilesTitle: "Certains fichiers ignorés",
    skippedFilesMsg: (count) =>
      `${count} fichier${count > 1 ? "s non pris en charge ont été ignorés" : " non pris en charge a été ignoré"}.`,
    unsupportedFileTitle: "Fichier non pris en charge",
    pickErrorTitle: "Sélection impossible",
    convertErrorTitle: "Conversion impossible",
    demoPdfErrorTitle: "Format non pris en charge",
    demoPdfErrorMsg: "Le fichier document.pdf n'est pas un fichier vidéo ou audio valide.",
  },
  dialogs: {
    pickOutputFolder: "Choisir le dossier de sortie",
    pickMediaFiles: "Choisir des médias à convertir",
    mediaFilterName: "Médias vidéo & audio",
  },
};

const EN: Translations = {
  nav: {
    mainAria: "Main navigation",
    sectionsAria: "Sections",
    home: "Home",
    history: "History",
    settings: "Settings",
    expandSidebar: "Expand sidebar",
    collapseSidebar: "Collapse sidebar",
    updateAvailable: "Update ready",
    updateAvailableTooltip: "Update available for DOWN+, yt-dlp, or FFmpeg",
    openGithub: "Open DOWN+ GitHub repository",
    openReleaseNotes: "View what’s new in this release",
    devVersion: "v27.0.0-beta.2",
  },
  home: {
    ariaHome: "DOWN+ Home",
    ariaDownloads: "Active downloads",
    heroTitles: [
      "Found a video you love?",
      "A hidden gem to set aside?",
      "A favorite worth keeping?",
      "A track to keep on hand?",
      "What are we downloading today?",
      "What shall we save?",
      "Got a link in mind?",
      "Got a file to convert?",
    ],
    inProgress: "In progress",
    completed: "Completed",
    hideCompleted: "Hide completed",
  },
  input: {
    placeholderIdle: "Paste a link or drop media here (right-click to paste).",
    placeholderSingleLocal: (fmt) =>
      `Ready to convert to ${fmt} — click + to add more files.`,
    placeholderMultiLocal: (count) =>
      `${count} files ready to convert — click + to add more.`,
    inputTitle: "Right-click to paste a link, or drop media to convert",
    inputAria: "YouTube, HLS, M3U8 link or local media file",
    addFileTitleIdle: "Select a video or audio file to convert",
    addFileTitleMore: "Add more media files to convert",
    addFileAria: "Select media files to convert",
    dropInlineHint: "Drop your media here to convert it",
    dropGlobalTitle: "Drop your media to convert it",
    sendDownload: "Start download",
    sendConvertSingle: (fmt) => `Convert to ${fmt}`,
    sendConvertMulti: (count) => `Convert ${count} files`,
    sendProbing: "Loading media metadata...",
    sendProbingFiles: "Analyzing local files...",
    sendWaiting: "Waiting for a link or media file",
    sendAriaDownload: "Start download",
    sendAriaConvert: "Start conversion",
    clearSelection: "Clear selection",
    clearLinkAria: "Clear link",
    removeFileAria: "Remove file",
    removeAllFiles: "Clear all",
    removeFileTooltip: (name) => `Remove ${name}`,
    multiSelectedCount: (count) => `${count} media files selected`,
    selectedFilesAria: "Selected files",
    episodesCount: (count) => (count === 1 ? "1 episode" : `${count} episodes`),
    episodesSelectedCount: (selected, total) => `${selected} / ${total} selected`,
    episodeLabel: (num) => `Episode ${num}`,
    selectAllEpisodes: "Select all",
    deselectAllEpisodes: "Deselect all",
    downloadEpisodeTitle: (num) => `Download episode ${num}`,
    downloadSelectedEpisodes: (count) =>
      count === 1 ? "Download 1 episode" : `Download ${count} episodes`,
    episodeQueuedLabel: "Queued",
    episodesListAria: "Available episodes",
    seasonsCount: (count) => (count === 1 ? "1 season" : `${count} seasons`),
    seasonTabLabel: (num) => `Season ${num}`,
    seasonsTabsAria: "Available seasons",
    selectSeasonAll: (num) => `All S${num}`,
    deselectSeasonAll: (num) => `Uncheck S${num}`,
    selectEntireSeries: "Whole series",
    clearAllEpisodes: "Clear all",
    episodesMultiSeasonSelected: (eps, seasons) =>
      seasons > 1
        ? `${eps} episodes selected (${seasons} seasons)`
        : eps === 1
          ? "1 episode selected"
          : `${eps} episodes selected`,
    serverPickerLabel: "Player",
    serverPickerAria: (epCode) => `Select player for ${epCode}`,
    serverLoading: "Loading…",
    serverUnavailable: "No server",
    serverDirectBadge: "Direct",
    serverEmbedBadge: "Embed",
    serverApplyPreset: "Default player",
    serverPresetBestDirect: "Auto (best direct)",
    serverLangAll: "All",
    movieServersHeading: "Player",
    playlistQueuedHeading: (count) => `Queue (${count})`,
    playlistSummary: (done, total, active, queued) => {
      const parts = [`${done}/${total} done`];
      if (active > 0) parts.push(`${active} active`);
      if (queued > 0) parts.push(`${queued} queued`);
      return parts.join(" • ");
    },
    playlistCancelAll: "Cancel all",
    playlistShowQueue: "Show queue",
    playlistHideQueue: "Collapse",
    playlistWaitingLabel: "Queued",
    playlistConcurrencyHint: "Sequential · 1 by 1",
    ytPlaylistVideosCount: (count) => (count === 1 ? "1 video" : `${count} videos`),
    ytPlaylistSelectedCount: (selected, total) => `${selected} / ${total} selected`,
    ytPlaylistSelectAll: "Select all",
    ytPlaylistSelectFiltered: "Select all filtered",
    ytPlaylistCurrentOnly: "This video only",
    ytPlaylistCurrentBadge: "Linked",
    ytPlaylistSearchPlaceholder: "Filter videos…",
    ytPlaylistSearchAria: "Filter playlist videos",
    ytPlaylistClearSearchAria: "Clear filter",
    ytPlaylistNoMatches: "No videos match this filter.",
    ytPlaylistListAria: "YouTube playlist videos",
    ytPlaylistDownloadSelected: (count) =>
      count === 1 ? "Download 1 video" : `Download ${count} videos`,
    ytPlaylistDownloadOneTitle: (title) => `Download "${title}"`,
    ytPlaylistCappedHint: (loaded, total) => `Showing first ${loaded} of ${total}`,
    retryLinkTitle: "Retry analyzing this link",
    retry: "Retry",
    clearErrorAria: "Clear error and link",
    probeProgressAria: "Analyzing media",
    audioLabel: "Audio",
    losslessLabel: "Lossless",
    maxLabel: "Max",
    maxFpsLabel: "Max FPS",
    originalLabel: "Original",
    originalFastLabel: "Original (fast)",
    hdLabel: "1080p (HD)",
    videoGroup: "Video",
    audioGroup: "Music / Audio",
    videoQualityGroup: "Video quality",
    fpsGroup: "Frame rate",
    audioBitrateGroup: "Audio bitrate",
    resolutionGroup: "Resolution",
    destinationGroup: "Destination",
    destDownPlus: "DOWN+ folder",
    destSource: "Source folder",
    destTitle: "Choose where to save the converted file",
    qualityTitleAvailable: (list) => `Available resolutions for this media (${list})`,
    qualityTitleDefault: "Choose video resolution",
    fpsTitleAvailable: (list) => `Available frame rates (${list})`,
    fpsTitleDefault: "Choose frame rate",
    audioBackToVideoTitle: "Switch back to Video mode",
    audioBackToVideoConvertTitle: "Switch back to Video conversion",
    audioBitrateTitle: "Choose audio bitrate",
    formatTitle: "Choose video or audio format",
    targetFormatTitle: "Choose target conversion format",
    resolutionTitle: "Choose output resolution",
    clipboardEmptyTitle: "Empty clipboard",
    clipboardEmptyMsg: "No link found in your clipboard.",
    clipboardDeniedTitle: "Clipboard access",
    clipboardDeniedMsg: "Press Ctrl+V in the input field to paste your link.",
    mediaFallback: "MEDIA",
  },
  linkErrors: {
    forbiddenTitle: "Access denied (403)",
    forbiddenMsg: "Enable browser cookies or update yt-dlp in Settings.",
    privateTitle: "Private or restricted media",
    privateMsg: "This media requires sign-in — enable browser cookies in Settings.",
    notFoundTitle: "Media not found",
    notFoundMsg: "This video was deleted, made private, or the link is invalid.",
    unsupportedTitle: "Unsupported link",
    unsupportedMsg: "No downloadable video or audio stream was found on this link.",
    networkTitle: "Site unreachable",
    networkMsg: "Unable to reach the server. Check the link or your connection.",
    ytdlpMissingTitle: "yt-dlp missing",
    ytdlpMissingMsg: "Install yt-dlp in one click from Settings → Updates.",
    invalidTitle: "Invalid link",
    invalidMsg: "Links must start with https:// or http://.",
    genericTitle: "Unable to load this link",
    genericFallback: "Check the URL and try again.",
  },
  card: {
    doneAlt: "Completed",
    remove: "Remove",
    removeTitle: "Remove from list",
    cancel: "Cancel",
    cancelTitle: "Cancel download",
    retry: "Retry",
    delete: "Delete",
    openFile: "Open file",
    openFolder: "Open folder",
    actionsFor: (title) => `Actions for ${title}`,
    progressFor: (title) => `Progress of ${title}`,
    cancelledFallback: "Download cancelled",
    audioBadge: "AUDIO",
    mediaBadge: "MEDIA",
    converterSource: "Converter",
    sourcePrefix: (label) => `Source: ${label}`,
  },
  history: {
    aria: "History",
    title: "History",
    emptySubtitle: "No downloaded media yet.",
    countSubtitle: (count) =>
      count === 1
        ? "1 item saved in your history."
        : `${count} items saved in your history.`,
    clearHistory: "Clear history",
    filterAria: "Filter history",
    filterAll: (count) => `All (${count})`,
    filterVideo: "Videos",
    filterAudio: "Audio",
    emptyTitle: "Your history is empty",
    emptyDesc:
      "Videos and music you download or convert from Home will appear here for quick access.",
    emptyCta: "Download media",
  },
  settings: {
    aria: "Settings",
    title: "Settings",
    saved: "Saved",
    languageTitle: "Language",
    languageDesc: "Choose the display language for the DOWN+ interface.",
    languageLabel: "Interface language",
    accessibilityTitle: "Accessibility",
    accessibilityDesc:
      "Disable home backdrop animations and cursor tracking to keep a static background and lower RAM/GPU usage.",
    reducedAnimationsAria: "Reduce animations",
    outputFolderTitle: "Output folder",
    browse: "Browse",
    open: "Open",
    resetDefault: "Default",
    resetDefaultTitle: "Reset to your Downloads folder",
    defaultFormatsTitle: "Default output formats",
    videoFormat: "Video format",
    videoQuality: "Video quality",
    fps: "Frame rate",
    audioFormat: "Audio format",
    audioBitrate: "Audio bitrate",
    perfTitle: "Performance & YouTube",
    perfDesc: (cpus) =>
      `Multi-threading (${cpus} cores detected), concurrent downloads, and browser cookies.`,
    multithreadingAria: "Enable multi-threading",
    threads: "Threads",
    threadsValue: (n) => `${n} threads`,
    concurrent: "Concurrent",
    concurrentMax: (n) => `${n} max`,
    concurrentAria: (n) => `${n} concurrent downloads`,
    cookiesLabel: "Browser cookies (anti-403)",
    cookiesNone: "None",
    clearCache: "Clear yt-dlp cache",
    updatesTitle: "Updates & engines",
    checkAllUpdates: "Check for updates",
    checking: "Checking…",
    versionAvailable: (v) => `v${v} available`,
    versionAvailableShort: (v) => `v${v} ready`,
    upToDate: "Up to date",
    missing: "Missing",
    install: "Install",
    installing: "Installing…",
    update: "Update",
    updating: "Updating…",
    installDeno: "Install Deno",
    jsEngine: (name) => `JS Engine (${name})`,
    appUpdateProgressAria: "Downloading DOWN+ update",
    noPublishedRelease: "No GitHub release published yet.",
  },
  setup: {
    readyTitle: "DOWN+ is ready",
    prepTitle: "Setting up DOWN+",
    readySubtitle: "All required engines are installed and ready to go.",
    missingSubtitle: (count) =>
      count === 1
        ? "1 required engine is missing on this PC. Install it in one click into DOWN+'s local folder (no admin rights needed)."
        : `${count} required engines are missing on this PC. Install them automatically in one click into DOWN+'s local folder (no admin rights needed).`,
    ytdlpDesc: "Download from YouTube, HLS/M3U8, and 1,000+ sites",
    ffmpegDesc: "HD/4K video muxing and MP3 / FLAC / WAV audio conversion",
    denoName: "Deno (YouTube JS Engine)",
    denoInstalledName: (name) => `JS Engine (${name})`,
    denoDesc: "Automatic YouTube anti-403 signature solver",
    installed: "Installed",
    installedVersion: (v) => `Installed • v${v}`,
    installingBadge: "Installing…",
    toInstallBadge: "Required",
    finishedStep: "Setup completed successfully",
    stepLabel: (step, total, tool) => `Step ${step} / ${total}${tool ? ` — ${tool}` : ""}`,
    progressAria: "Engine installation progress",
    continueBtn: "Continue",
    laterBtn: "Later",
    installingBtn: "Installing…",
    retryBtn: "Retry installation",
    installOneBtn: "Install in 1 click",
    installAllBtn: "Install all in 1 click",
  },
  updateBanner: {
    availableTitle: (v) => `DOWN+ v${v} available`,
    installingPhase: "Installing and restarting…",
    downloadingPct: (pct) => `Downloading: ${pct}%`,
    downloadingGeneric: "Downloading update…",
    defaultNotes: "A new version of DOWN+ is available.",
    closeAria: "Dismiss update notification",
    later: "Later",
    retry: "Retry",
    updateNow: "Update now",
    progressAria: "DOWN+ update progress",
  },
  toasts: {
    closeAria: "Dismiss notification",
    closeTitle: "Close",
    initErrorTitle: "Initialization error",
    openFileErrorTitle: "Unable to open file",
    openFolderErrorTitle: "Unable to open folder",
    skippedFilesTitle: "Some files were skipped",
    skippedFilesMsg: (count) =>
      count === 1
        ? "1 unsupported file was skipped."
        : `${count} unsupported files were skipped.`,
    unsupportedFileTitle: "Unsupported file",
    pickErrorTitle: "Selection failed",
    convertErrorTitle: "Conversion failed",
    demoPdfErrorTitle: "Unsupported format",
    demoPdfErrorMsg: "document.pdf is not a valid video or audio file.",
  },
  dialogs: {
    pickOutputFolder: "Choose output folder",
    pickMediaFiles: "Select media files to convert",
    mediaFilterName: "Video & Audio media",
  },
};

const RU: Translations = {
  nav: {
    mainAria: "Основная навигация",
    sectionsAria: "Разделы",
    home: "Главная",
    history: "История",
    settings: "Настройки",
    expandSidebar: "Развернуть меню",
    collapseSidebar: "Свернуть меню",
    updateAvailable: "Обновление",
    updateAvailableTooltip: "Доступно обновление для DOWN+, yt-dlp или FFmpeg",
    openGithub: "Открыть репозиторий DOWN+ на GitHub",
    openReleaseNotes: "Посмотреть изменения этой версии",
    devVersion: "v27.0.0-beta.2",
  },
  home: {
    ariaHome: "Главная DOWN+",
    ariaDownloads: "Активные загрузки",
    heroTitles: [
      "Нашли классное видео?",
      "Нашли что-то стоящее?",
      "Сохраним любимое?",
      "Трек всегда под рукой?",
      "Что скачаем сегодня?",
      "Что запишем на этот раз?",
      "Есть ссылка на примете?",
      "Нужно конвертировать файл?",
    ],
    inProgress: "В процессе",
    completed: "Завершено",
    hideCompleted: "Скрыть завершённые",
  },
  input: {
    placeholderIdle: "Вставьте ссылку или перетащите файл (ПКМ — вставить).",
    placeholderSingleLocal: (fmt) =>
      `Готово к конвертации в ${fmt} — нажмите +, чтобы добавить файлы.`,
    placeholderMultiLocal: (count) =>
      `${count} ${ruPlural(count, "файл готов", "файла готовы", "файлов готовы")} к конвертации — нажмите +, чтобы добавить ещё.`,
    inputTitle: "ПКМ — вставить ссылку, или перетащите файл для конвертации",
    inputAria: "Ссылка YouTube, HLS, M3U8 или локальный медиафайл",
    addFileTitleIdle: "Выбрать видео или аудио для конвертации",
    addFileTitleMore: "Добавить ещё файлы для конвертации",
    addFileAria: "Выбрать медиафайлы для конвертации",
    dropInlineHint: "Отпустите файл здесь для конвертации",
    dropGlobalTitle: "Отпустите файл для конвертации",
    sendDownload: "Начать загрузку",
    sendConvertSingle: (fmt) => `Конвертировать в ${fmt}`,
    sendConvertMulti: (count) =>
      `Конвертировать ${count} ${ruPlural(count, "файл", "файла", "файлов")}`,
    sendProbing: "Загрузка метаданных...",
    sendProbingFiles: "Анализ локальных файлов...",
    sendWaiting: "Ожидание ссылки или медиафайла",
    sendAriaDownload: "Начать загрузку",
    sendAriaConvert: "Начать конвертацию",
    clearSelection: "Очистить выбор",
    clearLinkAria: "Очистить ссылку",
    removeFileAria: "Убрать файл",
    removeAllFiles: "Убрать все",
    removeFileTooltip: (name) => `Убрать ${name}`,
    multiSelectedCount: (count) =>
      `Выбрано ${count} ${ruPlural(count, "файл", "файла", "файлов")}`,
    selectedFilesAria: "Выбранные файлы",
    episodesCount: (count) =>
      `${count} ${ruPlural(count, "эпизод", "эпизода", "эпизодов")}`,
    episodesSelectedCount: (selected, total) => `Выбрано ${selected} из ${total}`,
    episodeLabel: (num) => `Эпизод ${num}`,
    selectAllEpisodes: "Выбрать все",
    deselectAllEpisodes: "Снять выбор",
    downloadEpisodeTitle: (num) => `Скачать эпизод ${num}`,
    downloadSelectedEpisodes: (count) =>
      `Скачать ${count} ${ruPlural(count, "эпизод", "эпизода", "эпизодов")}`,
    episodeQueuedLabel: "В очереди",
    episodesListAria: "Доступные эпизоды",
    seasonsCount: (count) =>
      `${count} ${ruPlural(count, "сезон", "сезона", "сезонов")}`,
    seasonTabLabel: (num) => `Сезон ${num}`,
    seasonsTabsAria: "Доступные сезоны",
    selectSeasonAll: (num) => `Весь С${num}`,
    deselectSeasonAll: (num) => `Снять С${num}`,
    selectEntireSeries: "Весь сериал",
    clearAllEpisodes: "Сбросить",
    episodesMultiSeasonSelected: (eps, seasons) =>
      seasons > 1
        ? `Выбрано ${eps} ${ruPlural(eps, "эпизод", "эпизода", "эпизодов")} (${seasons} ${ruPlural(seasons, "сезон", "сезона", "сезонов")})`
        : `Выбрано ${eps} ${ruPlural(eps, "эпизод", "эпизода", "эпизодов")}`,
    serverPickerLabel: "Плеер",
    serverPickerAria: (epCode) => `Выбрать плеер для ${epCode}`,
    serverLoading: "Загрузка…",
    serverUnavailable: "Нет серверов",
    serverDirectBadge: "Прямой",
    serverEmbedBadge: "Плеер",
    serverApplyPreset: "Плеер по умолчанию",
    serverPresetBestDirect: "Авто (лучший прямой)",
    serverLangAll: "Все",
    movieServersHeading: "Плеер",
    playlistQueuedHeading: (count) => `Очередь (${count})`,
    playlistSummary: (done, total, active, queued) => {
      const parts = [`${done}/${total} готово`];
      if (active > 0) parts.push(`${active} активно`);
      if (queued > 0) parts.push(`${queued} в очереди`);
      return parts.join(" • ");
    },
    playlistCancelAll: "Отменить всё",
    playlistShowQueue: "Показать очередь",
    playlistHideQueue: "Свернуть",
    playlistWaitingLabel: "Ожидание",
    playlistConcurrencyHint: "По очереди · 1 за 1",
    ytPlaylistVideosCount: (count) => `${count} видео`,
    ytPlaylistSelectedCount: (selected, total) => `Выбрано ${selected} из ${total}`,
    ytPlaylistSelectAll: "Выбрать все",
    ytPlaylistSelectFiltered: "Выбрать найденные",
    ytPlaylistCurrentOnly: "Только это видео",
    ytPlaylistCurrentBadge: "Из ссылки",
    ytPlaylistSearchPlaceholder: "Фильтр видео…",
    ytPlaylistSearchAria: "Фильтровать видео плейлиста",
    ytPlaylistClearSearchAria: "Очистить фильтр",
    ytPlaylistNoMatches: "Нет видео, подходящих под фильтр.",
    ytPlaylistListAria: "Видео из плейлиста YouTube",
    ytPlaylistDownloadSelected: (count) => `Скачать ${count} видео`,
    ytPlaylistDownloadOneTitle: (title) => `Скачать «${title}»`,
    ytPlaylistCappedHint: (loaded, total) => `Показаны первые ${loaded} из ${total}`,
    retryLinkTitle: "Повторить анализ ссылки",
    retry: "Повторить",
    clearErrorAria: "Очистить ошибку и ссылку",
    probeProgressAria: "Анализ медиа",
    audioLabel: "Аудио",
    losslessLabel: "Без потерь",
    maxLabel: "Макс",
    maxFpsLabel: "Макс к/с",
    originalLabel: "Оригинал",
    originalFastLabel: "Оригинал (быстро)",
    hdLabel: "1080p (HD)",
    videoGroup: "Видео",
    audioGroup: "Музыка / Аудио",
    videoQualityGroup: "Качество видео",
    fpsGroup: "Кадров в секунду",
    audioBitrateGroup: "Битрейт аудио",
    resolutionGroup: "Разрешение",
    destinationGroup: "Куда сохранить",
    destDownPlus: "Папка DOWN+",
    destSource: "Папка исходника",
    destTitle: "Выберите папку для сохранения",
    qualityTitleAvailable: (list) => `Доступные разрешения (${list})`,
    qualityTitleDefault: "Выбрать разрешение видео",
    fpsTitleAvailable: (list) => `Доступная частота кадров (${list})`,
    fpsTitleDefault: "Выбрать частоту кадров",
    audioBackToVideoTitle: "Вернуться в режим видео",
    audioBackToVideoConvertTitle: "Вернуться к конвертации видео",
    audioBitrateTitle: "Выбрать битрейт аудио",
    formatTitle: "Выбрать формат видео или аудио",
    targetFormatTitle: "Выбрать целевой формат",
    resolutionTitle: "Выбрать выходное разрешение",
    clipboardEmptyTitle: "Буфер обмена пуст",
    clipboardEmptyMsg: "В буфере обмена не найдено ссылки.",
    clipboardDeniedTitle: "Доступ к буферу",
    clipboardDeniedMsg: "Нажмите Ctrl+V в поле ввода, чтобы вставить ссылку.",
    mediaFallback: "МЕДИА",
  },
  linkErrors: {
    forbiddenTitle: "Доступ запрещён (403)",
    forbiddenMsg: "Включите cookies браузера или обновите yt-dlp в Настройках.",
    privateTitle: "Приватный или ограниченный контент",
    privateMsg: "Требуется вход — включите cookies браузера в Настройках.",
    notFoundTitle: "Медиа не найдено",
    notFoundMsg: "Видео удалено, скрыто или ссылка введена неверно.",
    unsupportedTitle: "Ссылка не поддерживается",
    unsupportedMsg: "На этой странице не обнаружено видео- или аудиопотоков.",
    networkTitle: "Сайт недоступен",
    networkMsg: "Не удалось связаться с сервером. Проверьте ссылку или сеть.",
    ytdlpMissingTitle: "yt-dlp не найден",
    ytdlpMissingMsg: "Установите yt-dlp в один клик в Настройках → Обновления.",
    invalidTitle: "Неверная ссылка",
    invalidMsg: "Ссылка должна начинаться с https:// или http://.",
    genericTitle: "Не удалось загрузить ссылку",
    genericFallback: "Проверьте введённую ссылку.",
  },
  card: {
    doneAlt: "Завершено",
    remove: "Убрать",
    removeTitle: "Убрать из списка",
    cancel: "Отменить",
    cancelTitle: "Отменить загрузку",
    retry: "Повторить",
    delete: "Удалить",
    openFile: "Открыть файл",
    openFolder: "Открыть папку",
    actionsFor: (title) => `Действия для ${title}`,
    progressFor: (title) => `Прогресс: ${title}`,
    cancelledFallback: "Загрузка отменена",
    audioBadge: "АУДИО",
    mediaBadge: "МЕДИА",
    converterSource: "Конвертер",
    sourcePrefix: (label) => `Источник: ${label}`,
  },
  history: {
    aria: "История",
    title: "История",
    emptySubtitle: "Загруженных медиафайлов пока нет.",
    countSubtitle: (count) =>
      `${count} ${ruPlural(count, "запись сохранена", "записи сохранены", "записей сохранено")} в истории.`,
    clearHistory: "Очистить историю",
    filterAria: "Фильтр истории",
    filterAll: (count) => `Все (${count})`,
    filterVideo: "Видео",
    filterAudio: "Аудио",
    emptyTitle: "История пуста",
    emptyDesc:
      "Видео и музыка, загруженные или конвертированные на главной, появятся здесь для быстрого доступа.",
    emptyCta: "Загрузить медиа",
  },
  settings: {
    aria: "Настройки",
    title: "Настройки",
    saved: "Сохранено",
    languageTitle: "Язык",
    languageDesc: "Выберите язык интерфейса DOWN+.",
    languageLabel: "Язык интерфейса",
    accessibilityTitle: "Доступность",
    accessibilityDesc:
      "Отключает анимацию и реакцию фона на курсор на главном экране для снижения нагрузки на RAM и GPU.",
    reducedAnimationsAria: "Уменьшить анимации",
    outputFolderTitle: "Папка сохранения",
    browse: "Обзор",
    open: "Открыть",
    resetDefault: "По умолчанию",
    resetDefaultTitle: "Сбросить на папку Загрузки",
    defaultFormatsTitle: "Форматы вывода по умолчанию",
    videoFormat: "Формат видео",
    videoQuality: "Качество видео",
    fps: "Кадров в секунду",
    audioFormat: "Формат аудио",
    audioBitrate: "Битрейт аудио",
    perfTitle: "Производительность и YouTube",
    perfDesc: (cpus) =>
      `Многопоточность (обнаружено ядер: ${cpus}), параллельные загрузки и cookies браузера.`,
    multithreadingAria: "Включить многопоточность",
    threads: "Потоки",
    threadsValue: (n) => `${n} ${ruPlural(n, "поток", "потока", "потоков")}`,
    concurrent: "Одновременно",
    concurrentMax: (n) => `до ${n}`,
    concurrentAria: (n) => `До ${n} одновременных загрузок`,
    cookiesLabel: "Cookies браузера (анти-403)",
    cookiesNone: "Нет",
    clearCache: "Очистить кэш yt-dlp",
    updatesTitle: "Обновления и компоненты",
    checkAllUpdates: "Проверить обновления",
    checking: "Проверка…",
    versionAvailable: (v) => `Доступна v${v}`,
    versionAvailableShort: (v) => `v${v} доступна`,
    upToDate: "Актуально",
    missing: "Не найден",
    install: "Установить",
    installing: "Установка…",
    update: "Обновить",
    updating: "Обновление…",
    installDeno: "Установить Deno",
    jsEngine: (name) => `JS-движок (${name})`,
    appUpdateProgressAria: "Загрузка обновления DOWN+",
    noPublishedRelease: "Релизы на GitHub пока не опубликованы.",
  },
  setup: {
    readyTitle: "DOWN+ готов к работе",
    prepTitle: "Подготовка DOWN+",
    readySubtitle: "Все необходимые компоненты установлены и готовы.",
    missingSubtitle: (count) =>
      count === 1
        ? "На этом ПК отсутствует 1 необходимый компонент. Установите его в один клик в локальную папку DOWN+ (права администратора не требуются)."
        : `На этом ПК отсутствует ${count} ${ruPlural(count, "необходимый компонент", "необходимых компонента", "необходимых компонентов")}. Установите их в один клик в локальную папку DOWN+ (права администратора не требуются).`,
    ytdlpDesc: "Загрузка с YouTube, HLS/M3U8 и 1 000+ сайтов",
    ffmpegDesc: "Сборка видео HD/4K и конвертация аудио MP3 / FLAC / WAV",
    denoName: "Deno (JS-движок YouTube)",
    denoInstalledName: (name) => `JS-движок (${name})`,
    denoDesc: "Автоматический обход ошибки 403 на YouTube",
    installed: "Установлено",
    installedVersion: (v) => `Установлено • v${v}`,
    installingBadge: "Установка…",
    toInstallBadge: "Требуется",
    finishedStep: "Установка успешно завершена",
    stepLabel: (step, total, tool) => `Шаг ${step} / ${total}${tool ? ` — ${tool}` : ""}`,
    progressAria: "Прогресс установки компонентов",
    continueBtn: "Продолжить",
    laterBtn: "Позже",
    installingBtn: "Идёт установка…",
    retryBtn: "Повторить установку",
    installOneBtn: "Установить в 1 клик",
    installAllBtn: "Установить всё в 1 клик",
  },
  updateBanner: {
    availableTitle: (v) => `Доступна DOWN+ v${v}`,
    installingPhase: "Установка и перезапуск…",
    downloadingPct: (pct) => `Загрузка: ${pct}%`,
    downloadingGeneric: "Загрузка обновления…",
    defaultNotes: "Доступна новая версия DOWN+.",
    closeAria: "Закрыть уведомление об обновлении",
    later: "Позже",
    retry: "Повторить",
    updateNow: "Обновить",
    progressAria: "Прогресс обновления DOWN+",
  },
  toasts: {
    closeAria: "Закрыть уведомление",
    closeTitle: "Закрыть",
    initErrorTitle: "Ошибка инициализации",
    openFileErrorTitle: "Не удалось открыть файл",
    openFolderErrorTitle: "Не удалось открыть папку",
    skippedFilesTitle: "Часть файлов пропущена",
    skippedFilesMsg: (count) =>
      `${count} ${ruPlural(count, "неподдерживаемый файл пропущен", "неподдерживаемых файла пропущены", "неподдерживаемых файлов пропущено")}.`,
    unsupportedFileTitle: "Формат не поддерживается",
    pickErrorTitle: "Ошибка выбора файла",
    convertErrorTitle: "Ошибка конвертации",
    demoPdfErrorTitle: "Формат не поддерживается",
    demoPdfErrorMsg: "Файл document.pdf не является видео или аудиофайлом.",
  },
  dialogs: {
    pickOutputFolder: "Выберите папку сохранения",
    pickMediaFiles: "Выберите медиафайлы для конвертации",
    mediaFilterName: "Видео и аудио",
  },
};

export const TRANSLATIONS: Record<AppLanguage, Translations> = {
  fr: FR,
  en: EN,
  ru: RU,
};
