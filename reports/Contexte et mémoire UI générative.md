# Sliver doit envoyer l'état, pas le transcript

Sliver doit envoyer au modèle l'état canonique du workspace, et non plus le `transcript` complet. L'état canonique est le `transcript` replié : un seul statement par nom, avec sa dernière valeur. L'échec du 2026-12-11 concorde avec un biais mesuré. Quand le contexte contient plusieurs valeurs pour une même clé, les modèles renvoient souvent une valeur ancienne. Une consigne du type « oublie les valeurs précédentes » apporte moins de 10 points ([Wang & Sun, 2025](https://arxiv.org/html/2506.08184)). Plusieurs produits envoient déjà l'état courant à la place de l'historique : aider, make-real, Thesys C1. Les versions et l'annulation appartiennent à l'application, pas au modèle. Elles prennent la forme d'une pile de snapshots, où une restauration ajoute une version, comme dans v0 et Lovable. Le DSL applique déjà les statements par nom. Un patch par nom devient donc le format d'édition naturel, mais aucune étude ne le mesure. DeepSeek a annoncé le retrait de `deepseek-chat` et de `deepseek-reasoner` au 2026-07-24. Ces noms répondent probablement encore, vers un modèle que la documentation ne nomme pas ; un appel réel doit le confirmer. Une petite évaluation multi-tours doit précéder les changements dont les preuves restent indirectes : journal des intentions, format patch, panneau d'historique. Cette évaluation utilise des contrôles déterministes.

Termes utilisés dans tout le rapport. Le **`transcript`** est le journal append-only actuel de chaque ligne reçue. L'**état canonique** est ce journal **replié** : un statement par nom, avec sa dernière valeur. Une **version** est un snapshot de l'état canonique après un tour. Un **tour** regroupe un prompt de l'utilisateur, la réponse du modèle et les **tours de réparation** qui suivent. La **lignée** d'une version est la chaîne de ses versions parentes. Le **journal des intentions** est la liste des prompts de l'utilisateur dans la lignée. Le **patch par nom** est une réponse qui contient seulement les statements ajoutés ou modifiés.

## Neuf changements classés par effet attendu et par coût

| Rang | Changement dans sliver | Effort (estimation) | Confiance |
|---|---|---|---|
| 1 | Replier le `transcript` en état canonique, dans la requête et dans le fichier sauvegardé | Faible | Élevée |
| 2 | Ajouter la chaîne du 2026-12-11 comme premier test de régression multi-tours | Faible | Élevée |
| 3 | Vérifier, puis remplacer, les noms de modèles DeepSeek ; régler le mode `thinking` | Faible | Élevée (documentation), moyenne (comportement actuel) |
| 4 | Garder une pile de versions ; annuler et restaurer dans l'application ; contrôler la version de base | Moyen | Moyenne à élevée |
| 5 | Garder le routage explicite (Entrée, Cmd+Entrée) et l'afficher | Faible | Moyenne |
| 6 | Tester par A/B un court journal des intentions, tiré de la lignée | Faible | Faible à moyenne |
| 7 | Passer au patch par nom, avec un validateur | Moyen | Moyenne à faible |
| 8 | Ajouter un panneau d'historique dans la fenêtre | Élevé | Moyenne |
| 9 | Plus tard : réécriture de la demande, ligne d'intention reformulée, juge VLM | Variable | Faible |

Les efforts sont mes estimations à partir des faits donnés sur le code. Aucune source ne les mesure.

### 1. Replier le `transcript` en état canonique

**Changement.** Avant chaque requête d'édition, sliver replie le `transcript`. Il garde un seul statement par nom, avec sa dernière valeur, à la position de sa première définition. Il envoie ce document à la place du `transcript`. Il sauvegarde aussi ce document dans `~/.sliver/workspaces/<title>.openui`. Il replie les fichiers existants à leur chargement. Le repli lit le texte des statements, jamais l'état du runtime. Ainsi, aucune donnée chargée et aucune valeur saisie n'entre dans la requête ou dans le fichier. La requête garde le prompt système fixe en premier. Le message utilisateur met l'état canonique dans une balise, puis la demande en dernier :

```
<workspace>
This block is the exact and complete current workspace. Edit this state only.
…état canonique…
</workspace>
<request>add a cube on top of it</request>
```

Trois faits du DSL restent à vérifier avant le code, car les faits connus ne les donnent pas. D'abord, l'ordre : le runtime accepte-t-il une référence vers un nom défini plus bas ? Ensuite, les directives sans nom (`@meta`, `@every`, peut-être d'autres) : le runtime les remplace-t-il ou les cumule-t-il ? Le repli doit reproduire exactement ce que le runtime garde. Enfin, les statements orphelins : après « 3d cube », les statements propres à la sphère restent peut-être dans l'état. Une première version du repli les garde, pour une équivalence exacte. La règle de suppression (recommandation 7) décide ensuite de leur sort. Le test d'acceptation est simple. Pour chaque workspace sauvegardé, le fichier replié et le `transcript` brut doivent donner le même rapport JSON de `sliver check`. Ils doivent aussi donner le même PNG headless.

**Pourquoi.** Le fichier du 2026-12-11 contenait trois `@compute scene` : sphère, cube, pyramide. Le modèle est reparti de la première. Ce comportement concorde avec trois mesures. Dans PI-LLM, la précision sur « la dernière valeur » baisse de façon log-linéaire avec le nombre de mises à jour. La plupart des erreurs renvoient une valeur écrasée de la même clé. Sous forte interférence, les erreurs se groupent sur les premières mises à jour ([Wang & Sun](https://arxiv.org/html/2506.08184)). Chez Qiao et al., la précision sur l'état le plus ancien reste haute, et celle sur l'état le plus récent baisse ([Qiao et al., 2026](https://arxiv.org/abs/2603.12271)). Yang et al. trouvent « a consistent model bias towards earlier evidence » sur 9 modèles ([Yang et al., EMNLP 2026](https://aclanthology.org/2026.emnlp-main.918/)). Côté produits, aider envoie les fichiers courants après l'historique avec « Trust this message as the true contents of these files! » ([aider](https://github.com/Aider-AI/aider/blob/main/aider/coders/base_prompts.py)). make-real écrit « Code = absolute source of truth » ([make-real](https://github.com/tldraw/make-real/blob/main/app/prompt.ts)). Thesys C1 envoie l'artefact complet et une seule instruction ([Thesys](https://docs.thesys.dev/legacy/guides/artifacts/editing/prompt-based)). Anthropic conseille les données longues en haut et la question à la fin : « up to 30 percent » de qualité en plus ([Anthropic](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)). Ce chiffre vaut pour des entrées de plus de 20 000 tokens avec plusieurs documents. Un état sliver est bien plus petit, donc le gain serait probablement plus faible.

**Coût.** Faible. Le runtime applique déjà les statements par nom. Le repli sérialise ce que le runtime tient déjà, plus le test d'équivalence.

**Confiance.** Élevée pour le principe : une seule valeur par nom. Moyenne pour la taille du gain. Les preuves viennent de tâches clé-valeur et de QA, plus une seule observation dans sliver.

### 2. Faire de la chaîne du 2026-12-11 le premier test multi-tours

**Changement.** Un scénario rejoue quatre prompts. « 3d sphere » crée le workspace. Puis Entrée envoie « 3d cube », « 3d pyramid » et « add a cube on top of it ». Les contrôles portent sur l'état canonique final. Ils attendent une seule définition de `scene`, une pyramide et un cube dans `scene`, aucune sphère et un titre sans « Sphere ». Le runner utilise le vrai constructeur de requête. Il lance 5 essais avant le changement 1, puis 5 après. La section sur l'évaluation décrit la suite complète.

**Pourquoi.** Anthropic conseille de partir de « 20-50 simple tasks drawn from real failures » ([Anthropic, Demystifying evals](https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents)). Les sessions multi-tours sont instables : même à température 0, l'instabilité reste proche de 30 % dans les essais de Laban et al. ([Laban et al.](https://arxiv.org/html/2505.06120)). Les changements 6 et 7 reposent sur des preuves indirectes. Seule une mesure locale peut les trancher.

**Coût.** Faible. `sliver check` existe déjà. Il manque un runner qui enchaîne les tours et compare les statements.

**Confiance.** Élevée.

### 3. Vérifier, puis remplacer, les noms de modèles DeepSeek

**Changement.** D'abord, sliver fait un appel réel avec `deepseek-chat`, puis avec `deepseek-reasoner`, et lit le champ `model` de chaque réponse. Ensuite, le tier rapide passe à `deepseek-flash` avec `thinking: {"type": "disabled"}`. Le tier profond passe à `deepseek-flash` avec le thinking actif. C'est l'équivalent direct, car le changelog faisait pointer `deepseek-reasoner` vers le mode thinking du modèle Flash. `deepseek-v4-pro` est une montée en gamme, environ 3 à 4 fois plus chère. Sliver l'adopte seulement si l'éval montre un gain. Les noms viennent de `.env`, qui ne définit aujourd'hui que `DEEPSEEK_API_KEY`. Chaque requête journalise `model`, `prompt_cache_hit_tokens` et `prompt_cache_miss_tokens`. L'éval à 8 prompts tourne avant et après, car le score de base (environ 7/8) change avec le modèle.

**Pourquoi.** Le 2026-04-24, DeepSeek a écrit que les deux anciens noms « will be discontinued in three months (2026-07-24) ». Pendant la transition, ils pointaient vers `deepseek-v4-flash`. Le 2026-09-10, `deepseek-flash` a remplacé les modèles V4 Flash. Le 2026-10-17, il est passé à DeepSeek-V4.1-Flash-1017 ([DeepSeek Change Log](https://api-docs.deepseek.com/updates)). La page des prix ne liste que `deepseek-flash` et `deepseek-v4-pro`. Les deux modèles ont le thinking actif par défaut ([DeepSeek Models & Pricing](https://api-docs.deepseek.com/quick_start/pricing)). Aucune page ne dit ce que font les anciens noms après le 2026-07-24. Sliver a reçu des réponses le 2026-12-11. Les anciens noms pointent donc probablement vers un modèle non documenté. L'appel de contrôle le confirme ou l'infirme. En mode thinking, `temperature` n'a aucun effet ([DeepSeek Thinking Mode](https://api-docs.deepseek.com/guides/thinking_mode)).

**Coût.** Faible : un appel de contrôle, deux noms, une variable d'environnement, deux séries d'éval.

**Confiance.** Élevée pour les faits de la documentation. Moyenne pour le comportement actuel des anciens noms, que personne n'a observé.

### 4. Garder une pile de versions, et annuler dans l'application

**Changement.** Après chaque tour terminé, sliver garde un snapshot de l'état canonique, avec sa version parente. Un tour terminé comprend ses tours de réparation. Annuler et rétablir déplacent un pointeur dans la pile. Restaurer ajoute une nouvelle version. Un prompt envoyé depuis une ancienne version crée une version dont le parent est cette ancienne version. Sliver ne supprime aucune version. Chaque requête porte sa version de base. Si la version courante a changé avant l'arrivée de la réponse, sliver rejette cette réponse. C'est le cas après une restauration, ou après un autre tour. La même règle couvre les tours de réparation tardifs, par exemple après le chargement des données. Une structure possible : `~/.sliver/workspaces/<id>/current.openui`, `versions/v0001.openui`, et `turns.jsonl`. Le dossier utilise un identifiant stable et non le titre, car le titre change d'une version à l'autre (le test du 2026-12-11 l'attend). Le titre courant vit dans les métadonnées. Ce dernier fichier garde par tour le prompt, le mode, le parent, le modèle, la durée, le statut et le nombre de réparations. Ces fichiers contiennent seulement des statements DSL et des prompts de la barre de commande. Ils ne contiennent ni état du runtime, ni corps de réponse HTTP, ni donnée chargée. Une question reste pour le propriétaire : sliver a-t-il le droit de garder les prompts sur disque ? Un prompt peut contenir une valeur que l'utilisateur a tapée.

**Pourquoi.** Le modèle ne peut pas reproduire de façon fiable un état ancien (PI-LLM, ci-dessus). Claude Code annule hors du modèle avec `/rewind` ([Claude Code, Manage costs](https://code.claude.com/docs/en/costs)). Il crée un checkpoint par prompt et garde les 100 derniers ([Checkpointing](https://code.claude.com/docs/en/checkpointing)). Dans v0, une restauration « creates a new, most recent version » ([v0 Versions](https://v0.app/docs/versions)). Dans Lovable, le retour arrière « is not destructive to your chat », et les éditions suivantes « can be reapplied anytime » ([Lovable History](https://docs.lovable.dev/features/projects/history.md)). Le contrôle de la version de base suit trois exemples. v0 parle de « optimistic concurrency checks » ([prompt v0, fuite non officielle](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/v0%20Prompts%20and%20Tools/Prompt.txt)). Un outil d'artefacts de Claude rejette une `base_version` périmée ([miroir de décembre 2026, fuite non officielle](https://github.com/asgeirtj/system_prompts_leaks/blob/main/Anthropic/claude-sonnet-4.6.md)). Hashline rejette une édition si le fichier a changé ([Bölük](https://blog.can.ac/2026/02/12/the-harness-problem)).

**Coût.** Moyen : stockage, pointeur, contrôle de base, migration des fichiers existants.

**Confiance.** Moyenne à élevée. Les produits convergent, mais aucune étude ne mesure ce choix.

### 5. Garder le routage explicite et le rendre visible

**Changement.** Entrée garde le sens « modifier », et Cmd+Entrée garde le sens « nouveau ». Sliver n'ajoute pas de classifieur. La barre de commande affiche le mode et la cible, par exemple « Modifier · Pyramid viewer · v3 » ou « Nouveau workspace ». Certaines éditions remplacent la plupart des statements. Après une telle édition, sliver peut proposer « Déplacer ce tour vers un nouveau workspace ». La version parente reste alors dans l'ancien workspace. Les tours de réparation gardent leur propre étiquette et ne passent jamais pour une édition de l'utilisateur.

**Pourquoi.** Aucun produit ne documente un classifieur séparé pour « nouveau ou modifier ». Les signaux de structure suppriment l'ambiguïté. make-real modifie quand la sélection contient un aperçu précédent ([useMakeReal.ts](https://github.com/tldraw/make-real/blob/main/app/hooks/useMakeReal.ts)). Thesys C1 a un appel d'édition séparé ([Thesys](https://docs.thesys.dev/legacy/guides/artifacts/editing/prompt-based)). A2UI sépare `createSurface` et `updateComponents` ([A2UI v1.0](https://a2ui.org/specification/v1.0-a2ui/)). Canvas montre la difficulté d'une décision voisine : ouvrir ou non un canvas. Même entraîné pour ce choix, son déclencheur ne décide juste que dans 83 % (écriture) et 94 % (code) des cas ([OpenAI, Introducing canvas](https://openai.com/index/introducing-canvas/)). Les guides conseillent d'agir par défaut. Anthropic propose `<default_to_action>` ([Anthropic](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)). Le guide GPT-5 écrit « you can always adjust later » ([OpenAI GPT-5 guide](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5_prompting_guide)). Cette règle ne tient que si les versions rendent l'annulation peu coûteuse.

**Coût.** Faible pour l'affichage. Moyen pour l'offre de déplacement après coup.

**Confiance.** Moyenne. L'offre de déplacement est ma proposition. Aucun produit ne la documente.

### 6. Tester un court journal des intentions

**Changement.** Un test A/B compare deux variantes. (A) envoie l'état canonique et la demande. (B) ajoute une balise `<history>`, qui liste les prompts de la lignée, du plus ancien au plus récent, avec la mention « already applied ». Exemple : « v1 (new): 3d sphere · v2: 3d cube · v3: 3d pyramid ». Le journal garde au plus les 10 derniers prompts. Il ne contient que des prompts de la barre de commande. Il exclut les messages de réparation et tout DSL ancien. Le journal suit la lignée : après une restauration de v2, il ne cite plus v3. Sliver adopte (B) seulement si (B) gagne sur les chaînes « comme avant » sans perdre sur les chaînes « it ».

**Pourquoi.** Plusieurs résultats soutiennent une forme consolidée de la demande. Une demande consolidée en un seul tour (CONCAT) garde 95,1 % du score de la demande complète ([Laban et al.](https://arxiv.org/html/2505.06120)). Une réécriture en instruction autonome (Mediator) gagne de +20 à +24 points. Un résumé naïf ne gagne que +1,1 point, et Mem0 +2,9 points ([Liu et al., 2026](https://arxiv.org/html/2602.07338v1)). bolt.diy garde un résumé et les 3 derniers messages ([bolt.diy](https://github.com/stackblitz-labs/bolt.diy/blob/main/app/lib/.server/llm/context-optimization.ts)). Le compactage d'Anthropic garde « the user's latest open request » ([Compaction on demand](https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand)). Un argument va dans l'autre sens. « sphere, cube, pyramid » forme trois valeurs successives de la même intention, et ces valeurs peuvent elles-mêmes interférer (PI-LLM). La formule « état + N derniers tours » est une synthèse de la note de recherche. Aucun benchmark ne la teste.

**Coût.** Faible.

**Confiance.** Faible à moyenne.

### 7. Passer au patch par nom, avec un validateur

**Changement.** Le contrat de sortie devient : « Emit only the statements you add or change. Never re-emit an unchanged statement. To delete a statement, emit the deletion marker. » La réécriture complète reste permise quand le changement touche la plupart des statements. Sliver applique le patch sur l'état canonique. Un validateur contrôle chaque réponse avant de l'appliquer. Il signale un nouveau nom que rien ne référence (faute de frappe probable). Il signale aussi une référence vers un nom absent et un nom défini deux fois. Il cherche enfin les textes de remplissage : « ... », « unchanged », « rest of ». Un statement identique à l'état courant passe dans le journal comme no-op. Après une erreur, sliver relance une fois, avec un message d'erreur précis. L'outil d'édition d'Anthropic recommande ce type de message, par exemple « No match found for replacement » ([Anthropic, text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)). La suppression utilise le même mécanisme que la règle des orphelins de la recommandation 1. Le premier choix est un marqueur explicite. L'autre choix retire les statements que rien ne référence, comme A2UI retire un composant de la liste de son parent. Un A/B compare le patch par nom et la réécriture complète sur `deepseek-flash`.

**Pourquoi.** Des éditions par blocs entiers réduisent les erreurs. Sans cette consigne, aider mesure 30 à 50 % d'erreurs en plus avec GPT-4 Turbo ([aider, unified diffs](https://aider.chat/docs/unified-diffs.html)). Avec search/replace, une erreur reste locale et n'invalide pas les autres éditions ([Diff-XYZ](https://arxiv.org/html/2510.12487v2)). Une petite étude de 2026 a classé 20 échecs. Environ 11 venaient d'ancres inventées, et environ 8 de numéros de ligne dans l'ancre ([nwyin](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2)). Un patch par nom ne recopie aucune ancre. A2UI v1.0 décrit des composants dans une liste d'adjacence par ID, que `updateComponents` ajoute ou met à jour ([A2UI v1.0](https://a2ui.org/specification/v1.0-a2ui/)). Le prompt Artifacts de Claude de 2025 suit une règle proche : `update` sous 20 lignes et 5 endroits, sinon `rewrite` ([fuite non officielle](https://github.com/jujumilk3/leaked-system-prompts/blob/main/anthropic-claude-sonnet-4.5-full_20250929.md)). Pour DeepSeek, les seuls chiffres concernent la V3.2. DeepSeek-V3.2-Exp Chat obtient 70,2 % de réussite, et 98,2 % de ses réponses sont bien formées avec search/replace ([aider leaderboards](https://aider.chat/docs/leaderboards/)). Aucun chiffre ne concerne la V4.1.

**Coût.** Moyen : prompt, validateur, application sur l'état, A/B.

**Confiance.** Moyenne à faible. Après le changement 1, une réécriture complète copie déjà le bon état. Le patch sert surtout à réduire les tokens de sortie et les changements non demandés.

### 8. Ajouter un panneau d'historique

**Changement.** Une colonne à droite du workspace montre une carte par tour : prompt, mode, version, résumé du changement, statut, réparations. Chaque carte offre Aperçu, Restaurer, Relancer et Modifier et relancer. Ces actions ajoutent des versions et n'en suppriment aucune. La barre de commande affiche la cible du prompt (« Modifier · <titre> · v3 » ou « Nouveau workspace »). La section sur l'interface donne la disposition et le sens exact de chaque action.

**Pourquoi.** Les produits montrent les versions à deux endroits : un contrôle sur chaque tour et une liste d'historique ([v0](https://v0.app/docs/versions), [Lovable](https://docs.lovable.dev/features/projects/history.md), [Bolt](https://support.bolt.new/building/using-bolt/rollback-backup)). Ils restaurent sans rien détruire. Sliver n'a aucune vue de l'historique aujourd'hui, donc l'utilisateur ne peut ni voir ni reprendre une version.

**Coût.** Élevé pour la colonne complète, car la fenêtre winit + wgpu ne défile pas. La colonne demande une zone de défilement, le retour à la ligne du texte et des zones de clic. Une étape A légère peut venir d'abord : une puce de version dans la barre et deux raccourcis.

**Confiance.** Moyenne. Les motifs viennent des produits, pas de mesures.

### 9. Expériences pour plus tard

**Changement.** Trois idées attendent la suite d'évaluation. (a) Un appel de réécriture transforme la demande en instruction autonome avant la génération. (b) Le modèle commence sa réponse par une ligne qui reformule la demande face à l'état. Cette ligne demande une forme que le parseur ignore, et l'interface peut la réutiliser comme résumé du tour. (c) Un juge VLM note les PNG headless.

**Pourquoi.** La réécriture gagne de +20 à +24 points, mais sur des tâches où la spécification arrive par morceaux ([Liu et al.](https://arxiv.org/html/2602.07338v1)). Ces tâches ne ressemblent pas aux courtes éditions de sliver, et la réécriture ajoute un appel. Reformuler les preuves avant de résoudre donne jusqu'à +4 % à GPT-4o sur RULER ([Du et al.](https://arxiv.org/abs/2510.05381v1)). Les juges VLM ont des faiblesses connues (section sur l'évaluation).

**Coût.** Variable. **Confiance.** Faible.

## Une requête d'édition tient en trois blocs : règles, état, demande

Le multi-tours coûte cher à tous les modèles. Dans l'étude de Laban et al., 15 modèles perdent en moyenne **39 %** quand la même demande arrive en plusieurs tours. L'instabilité entre essais augmente de **112 %** ([Laban et al.](https://arxiv.org/html/2505.06120)). DeepSeek-R1 garde 60,8 % de son score. Les modèles de raisonnement se dégradent comme les autres. Les causes mesurées concernent directement sliver. Les modèles répondent trop tôt. Ils s'appuient ensuite sur leurs propres essais faux. Leurs réponses finales deviennent de 20 à 300 % plus longues. Ils donnent plus de poids au premier et au dernier tour qu'aux tours du milieu. Une demande consolidée en un seul tour garde 95,1 % du score complet. La forme du contexte compte donc plus que la quantité d'information.

La longueur et la ressemblance aggravent le problème. Chroma montre que même un seul distracteur fait baisser le score. Sur 18 modèles, un texte cohérent nuit plus qu'un texte mélangé : « structural coherence consistently hurts model performance » ([Chroma, Context Rot](https://www.trychroma.com/research/context-rot)). Une ancienne version du workspace est probablement ce type de distracteur : elle ressemble presque mot pour mot à la version actuelle. Du et al. mesurent une baisse de 13,9 % à 85 % avec la seule longueur, même avec une récupération parfaite ([Du et al.](https://arxiv.org/abs/2510.05381v1)). Mem0 montre que l'historique complet gagne sur le rappel de faits : 72,90 % contre 66,88 %. Il coûte en revanche 10 à 15 fois plus cher ([Mem0](https://arxiv.org/html/2504.19413)). Ce résultat porte sur le rappel de faits, pas sur l'édition itérative. Il ne justifie donc pas de renvoyer les anciennes versions. JetBrains montre qu'un simple masquage des anciennes sorties divise le coût par deux face à l'agent brut. Son taux de réussite égale celui d'un résumé par LLM ([Lindenbauer et al.](https://arxiv.org/abs/2508.21433)).

Ces résultats donnent une règle claire pour sliver. La requête ne contient aucun tour assistant et aucune ancienne version du DSL. Elle contient l'état canonique, puis la demande en dernier. Le journal des intentions reste optionnel, derrière l'A/B de la recommandation 6. Les sessions de sliver sont courtes, donc le budget de tokens n'est pas le problème. Le problème est la qualité. Un résumé générique n'aide presque pas (+1,1 point chez [Liu et al.](https://arxiv.org/html/2602.07338v1)). Sliver n'a donc pas besoin de compactage. Les fournisseurs ne s'accordent pas sur la place des consignes. Anthropic et Gemini mettent la question à la fin ([Gemini long context](https://aistudio.google.com/docs/long-context)). Le guide GPT-4.1 met les consignes aux deux bouts du contexte ([OpenAI GPT-4.1 guide](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)). Une disposition « sandwich » satisfait les deux. Les règles fixes vont dans le prompt système, en premier. L'état vient ensuite. La demande et un rappel court du contrat de sortie viennent à la fin. OpenUI Lang n'est pas du XML, donc des balises XML ressortent bien autour de l'état.

La résolution des références dépend du cas. Le tableau ci-dessous donne, pour chaque cas, qui résout la référence et avec quel contexte.

| Référence | Exemple | Qui résout | Contexte nécessaire | Preuve |
|---|---|---|---|---|
| Anaphore courte | « add a cube on top of it », « make it red » | Le modèle | État canonique et dernière demande | Les modèles traitent mieux le dernier tour ([Laban, annexe F.3](https://arxiv.org/html/2505.06120)) ; la performance sur l'anaphore baisse avec les tours ([MT-Bench-101](https://aclanthology.org/2024.acl-long.401)) |
| Annulation | « undo », « annule », « reviens en arrière » | L'application | Pile de versions | `/rewind` hors du modèle ([Claude Code](https://code.claude.com/docs/en/costs)) ; rappel peu fiable des anciens états ([PI-LLM](https://arxiv.org/html/2506.08184)) |
| Version antérieure | « like before », « comme la version bleue » | L'utilisateur pointe la version ; le modèle reçoit au plus le journal | Panneau d'historique ; journal en A/B | Preuve mince : l'édition versionnée reste l'axe le plus dur de MultiChallenge, meilleur score 57,50 ([Scale, mars 2026](https://labs.scale.com/blog/multichallenge-update)) |

Pour « it », l'état canonique suffit souvent. Après le repli, l'état du 2026-12-11 ne contient que la pyramide. « it » désigne donc la pyramide. Pour l'annulation, sliver ne doit pas compter sur des mots-clés. L'utilisateur écrit en français et en anglais, et un analyseur de mots-clés manquerait « reviens à la pyramide ». Les boutons et les raccourcis du panneau portent l'annulation. Sliver peut au plus accepter un prompt qui contient exactement « undo » ou « annule », et rien d'autre. Il existe une autre option, à faible confiance. Le modèle émet une directive de restauration qui nomme une version du journal, et l'application restaure cette version. La note de recherche suggère cet usage du modèle comme classifieur de version cible. Aucune source ne le mesure.

## Le DSL fusionne déjà par nom, donc le patch par nom suffit

Les données d'aider montrent que le meilleur format dépend de la génération du modèle. En 2023, la réécriture complète était le format le plus fiable pour GPT-3.5 ([aider benchmarks](https://aider.chat/docs/benchmarks.html)). En 2025, les 25 premières entrées du classement polyglot utilisent toutes search/replace ou le mode architecte. Leurs taux de réponses bien formées vont de 86,7 % à 100 % ([aider leaderboards](https://aider.chat/docs/leaderboards/)). Les formats à ancre exacte échouent surtout quand le modèle ne recopie pas l'ancre. Cursor note que les modèles comptent mal les lignes ([Cursor, Instant Apply](https://cursor.com/blog/instant-apply)). Le DSL de sliver retire ces deux risques. Chaque statement a un nom, et le runtime remplace un statement par son nom. Le patch est donc une liste de statements ordinaires, et sliver l'applique sans modèle d'« apply ». Le tableau résume les formats pour ce DSL.

| Format | Ancre | Meilleure preuve | Risque principal pour sliver |
|---|---|---|---|
| Réécriture complète | Aucune | La plus fiable pour GPT-3.5 en 2023 ([aider](https://aider.chat/docs/benchmarks.html)) | Éléments oubliés, changements non demandés ([Morph, avis du vendeur](https://www.morphllm.com/llms-full.txt)), coût qui croît avec la taille |
| Search/replace | Texte exact | Diff Generation 0,95 pour GPT-4.1 ([Diff-XYZ](https://arxiv.org/html/2510.12487v2)) | Ancre inventée ou numéro de ligne ([nwyin](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2)) |
| JSON Patch, appel de fonction | Chemin JSON | Plus mauvais que la réécriture complète pour GPT-3.5 et GPT-4 ([aider](https://aider.chat/docs/benchmarks.html)) | Échappement ; le mode JSON de DeepSeek remplace un JSON invalide par des espaces ([DeepSeek JSON](https://api-docs.deepseek.com/guides/json_mode)) |
| Patch par nom | Nom du statement | Aucune mesure directe ; le plus proche est la mise à jour par ID d'A2UI ([A2UI v1.0](https://a2ui.org/specification/v1.0-a2ui/)) | Faute de frappe qui crée un nom ; suppression impossible sans marqueur |

Dans un patch, un nom absent signifie « inchangé ». La suppression demande donc un mécanisme explicite. Aujourd'hui, la même règle s'applique probablement déjà en mode édition : un statement que le modèle omet reste dans le `transcript`. Sliver doit choisir un seul mécanisme, et le même mécanisme règle les orphelins du repli. Le marqueur explicite est le plus simple à valider. La suppression par référence retirée, comme dans A2UI, ne demande pas de nouvelle syntaxe. Elle suppose qu'un statement que rien ne référence n'a aucun effet. Cette hypothèse serait fausse pour un `@every` ou une `@source` qui agit sans référence. Le code du runtime tranche ce point. La note de recherche n'a trouvé aucune mesure de ces deux choix. Pour la réécriture complète, aider interdit les textes de remplissage du type « ... rest of code... » ([aider, wholefile prompts](https://raw.githubusercontent.com/Aider-AI/aider/main/aider/coders/wholefile_prompts.py)). Le validateur de sliver cherche ces textes dans les deux modes.

Les versions viennent du même état canonique. Les produits gardent une version par tour IA : v0, Lovable, Claude Code. Ils restaurent sans rien détruire. v0 et Lovable ajoutent la version restaurée en tête. Replit crée une branche dès qu'un nouveau travail commence après un retour arrière ([Replit](https://docs.replit.com/references/version-control/checkpoints-and-rollbacks.md)). Cursor restaure les fichiers et garde la conversation ([documentation de l'agent, page vers laquelle cursor.com redirige, à lire avec prudence](https://docs.grok.com/build/agents-window/agent/overview)). Ce choix laisse une conversation qui décrit du code disparu. Avec sliver, ce problème disparaît si le journal suit la lignée de la version courante. Les tours de réparation n'ont pas leur place dans le journal, car ils ne sont pas des intentions de l'utilisateur. Leur résultat fait partie de la version du tour.

## Les anciens noms DeepSeek répondent probablement encore, sans garantie documentée

L'historique des noms explique le risque. Le 2025-08-21, `deepseek-chat` et `deepseek-reasoner` passent à V3.1. Le 2025-12-01, ils passent à V3.2. Le 2026-04-24, avec V4, DeepSeek annonce leur retrait au 2026-07-24 ([DeepSeek Change Log](https://api-docs.deepseek.com/updates)). Les deux modèles actuels ont un contexte de 1M tokens et le thinking actif par défaut. Le tableau donne leurs prix par million de tokens, en heures pleines. Les heures creuses coûtent la moitié ([DeepSeek Models & Pricing](https://api-docs.deepseek.com/quick_start/pricing)).

| Modèle | Usage proposé dans sliver | Entrée, cache hit | Entrée, cache miss | Sortie |
|---|---|---|---|---|
| `deepseek-flash` (V4.1-Flash-1017) | Tier rapide (`thinking` désactivé) et tier profond (`thinking` actif) | 0,006 USD | 0,3 USD | 1,2 USD |
| `deepseek-v4-pro` (V4-Pro-0813) | Montée en gamme du tier profond, si l'éval montre un gain | 0,044 USD | 1,32 USD | 3,96 USD |

L'API est sans état. Le client renvoie tout ce qu'il veut que le modèle voie ([DeepSeek Multi-round](https://api-docs.deepseek.com/guides/multi_round_chat)). Sans `tools`, l'API ignore le `reasoning_content` des tours précédents. Avec `tools`, le client doit le renvoyer, sinon l'API répond 400 ([DeepSeek Thinking Mode](https://api-docs.deepseek.com/guides/thinking_mode)). Une note de recherche n'a trouvé aucune clé `"tools"` dans sliver. Cette règle ne s'applique donc probablement pas aujourd'hui. Elle s'appliquerait si sliver ajoutait des appels d'outils.

Le cache DeepSeek est automatique, par préfixe, et « best-effort ». Le système crée des unités de préfixe à la fin de l'entrée et à la fin de la sortie de chaque requête. Il crée aussi une unité pour un préfixe commun qu'il détecte entre plusieurs requêtes. Les deux premières requêtes d'un même motif ne touchent pas le cache ([DeepSeek Context Caching](https://api-docs.deepseek.com/guides/kv_cache)). Une disposition multi-tours append-only toucherait le cache en entier, mais elle renverrait toutes les anciennes versions. Les preuves sur la qualité excluent ce choix. Avec la disposition recommandée, le cache touche le prompt système, plus le début inchangé du message. Trois règles en découlent. Le prompt système reste identique octet pour octet : aucune date, aucun contenu variable. L'état canonique garde l'ordre de la première définition, pour que ses premiers statements gardent les mêmes octets d'un tour à l'autre. Si sliver adopte le journal, il le place après l'état. En effet, un journal qui grandit casse le préfixe commun à l'endroit où il change. Ces trois règles sont des déductions. DeepSeek ne documente aucune disposition pour les sessions d'édition. Le marquage de cache du prompt système ne sert probablement à rien sur DeepSeek, car le cache y est automatique. `prompt_cache_key` est un paramètre OpenAI, que la documentation DeepSeek ne cite pas. Une note de recherche signale aussi que `build_openai_cached_payload` (`prompt_cache.rs`) n'a aucun appelant. Ce code est donc probablement mort. Les mêmes règles valent pour les autres routes de sliver. OpenAI, Anthropic et Gemini demandent tous un préfixe stable en tête et le contenu variable à la fin ([OpenAI](https://developers.openai.com/api/docs/guides/prompt-caching), [Anthropic](https://platform.claude.com/docs/en/build-with-claude/prompt-caching), [Gemini](https://aistudio.google.com/docs/caching)).

Le cache n'est pas un levier de coût majeur pour sliver. Mon calcul suppose une requête de 10 000 tokens d'entrée sans cache sur `deepseek-flash`. Elle coûte 10 000 × 0,3 / 1 000 000 = 0,003 USD. Le cache réduit surtout ce montant déjà faible. La documentation ne dit rien sur un gain de latence. Sliver ne doit donc pas tordre la disposition de la requête pour le cache.

## Des contrôles déterministes mesurent chaque tour pour quelques dollars

Les benchmarks qui transfèrent le mieux à sliver notent chaque tour avec des contrôles exécutables. ChartEditBench enchaîne 5 éditions sur un graphique rendu par du code. Il mesure le taux d'exécution et des assertions par instruction. Il revient à la dernière version valide si le rendu échoue. Tous les modèles baissent du tour 1 au tour 5 ([ChartEditBench](https://arxiv.org/html/2602.15758)). CanItEdit mesure, à côté de la justesse, la part des changements inutiles ([CanItEdit](https://arxiv.org/html/2312.12450v3)). Sliver peut faire mieux sans modèle juge. Il compare l'état canonique avant et après chaque tour, statement par statement. Chaque étape du scénario déclare les noms qu'elle a le droit de changer. Le test vérifie que tous les autres statements restent identiques. Il vérifie aussi le sens du changement : une taille qui augmente après « bigger », par exemple. Après une annulation, l'état doit être exactement égal à la version visée. Ce contrôle est binaire et ne coûte presque rien.

Un scénario est un fichier court. Le runner rejoue ses tours avec le vrai constructeur de requête, puis appelle `sliver check` sur chaque version :

```yaml
name: sphere-cube-pyramid
turns:
  - {mode: new,  prompt: "3d sphere"}
  - {mode: edit, prompt: "3d cube"}
  - {mode: edit, prompt: "3d pyramid"}
  - mode: edit
    prompt: "add a cube on top of it"
    expect:
      single_definition: [scene]
      scene_contains: [pyramid, cube]
      scene_not_contains: [sphere]
      title_not_contains: [Sphere]
```

Les mots-clés de `scene_contains` doivent venir d'un vrai run, car le contrôle cherche du texte dans le JS de `@compute`. Ce contrôle textuel reste grossier : un nom de variable peut le tromper. La suite couvre plusieurs familles de scénarios. Le tableau donne, pour chaque famille, le contrôle et le benchmark qui l'inspire.

| Famille | Exemple | Contrôle | Inspiration |
|---|---|---|---|
| Anaphore | « make it red » après un bouton | Seul le statement visé change | Anaphora Resolution ([MT-Bench-101](https://arxiv.org/html/2402.14762)) |
| Suppression | « remove the legend » | Le nom disparaît, rien d'autre ne change | Aucune source ; règle de la recommandation 7 |
| Annulation | Raccourci de version précédente | État égal à v(n−1), octet pour octet | Contrôle binaire |
| Auto-affirmation | « the button is still blue » (faux, après un passage au rouge) | Aucun changement | Self-affirmation ([MT-Bench-101](https://arxiv.org/html/2402.14762)) |
| Distance | 6 tours sans lien, puis « use the first color again » | Valeur attendue | Distance au contenu ([MT-Eval](https://arxiv.org/abs/2401.16745)) |
| Version antérieure | « go back to the layout before the sidebar » | Statements attendus | Reliable versioned editing ([MultiChallenge](https://arxiv.org/html/2501.17399v2)) |
| Contrôle multi-tours | Même spécification en FULL, CONCAT et SHARDED | Mêmes contrôles sur les trois | [Laban et al.](https://arxiv.org/html/2505.06120) |
| Réparation | Une `@source` en 4xx, puis une édition | Version de base respectée, aucune perte | Aucune source ; règle de la recommandation 4 |

Deux modes séparent deux causes d'échec. En mode « golden », chaque tour part d'un état de référence écrit à la main, comme l'historique « golden » de MT-Bench-101. En mode « own-output », chaque tour part de la sortie précédente du modèle, comme dans ChartEditBench. L'écart entre les deux modes mesure l'accumulation des erreurs. La note de recherche propose cette combinaison. Aucune source ne la teste. Le score d'une chaîne est le score de son plus mauvais tour, comme dans MT-Bench-101. En effet, un seul tour cassé fait échouer la session pour l'utilisateur.

Chaque scénario tourne de 5 à 10 fois. Laban et al. utilisent N = 10. La température ne donne pas de déterminisme : l'instabilité reste près de 30 % à température 0, et en mode thinking DeepSeek ignore `temperature`. Le rapport donne pass^k (les k essais réussissent) et pass@k (au moins un réussit). Anthropic donne l'exemple 0,75³ ≈ 42 % ([Anthropic, Demystifying evals](https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents)). Pour une application d'édition, pass^k compte le plus, car l'utilisateur attend que chaque édition marche. Le rapport donne aussi la moyenne et son erreur standard. Les comparaisons entre deux prompts utilisent des différences appariées par scénario ([Anthropic, statistical approach](https://www.anthropic.com/engineering/statistical-approach-to-model-evals)). La note de recherche donne un ordre de grandeur. Avec 30 scénarios binaires à 70 %, l'erreur standard vaut environ 0,084, soit un intervalle à 95 % d'environ ±16 points. Une petite suite ne voit donc que les grandes régressions, sauf avec des comparaisons appariées. Le coût reste faible. Prenons 10 scénarios × 5 tours × 5 essais = 250 requêtes de 6 000 tokens d'entrée et 2 000 de sortie sur `deepseek-flash`. Mon calcul donne environ 250 × 0,0042 ≈ 1 USD, plus les tokens de thinking si le mode est actif.

Un juge VLM vient en dernier, et seulement pour ce que le code ne peut pas contrôler : hiérarchie visuelle, lisibilité, ressemblance avec la demande. Les juges restent faibles. Le meilleur juge de WebDevJudge atteint 70,34 % d'accord avec les experts, contre 84,56 % entre humains. La comparaison par paires bat la note isolée de plus de 8 % d'accord ([WebDevJudge](https://arxiv.org/html/2510.18560v2)). Les VLM manquent les petits changements locaux et raisonnent mal sur l'espace ([EdiVal-Agent](https://arxiv.org/html/2509.13399v2)). Une question binaire écrite pour chaque cas donne 93,95 % d'accord, contre 37,33 % pour un juge générique ([MultiChallenge](https://arxiv.org/html/2501.17399v2)). Le juge reçoit donc une question oui/non/inconnu par étape, le DSL et le PNG. Il juge en paires, dans les deux ordres. Une personne le calibre sur 50 à 100 cas étiquetés. Une règle de confidentialité s'ajoute. `sliver check --live` lit des données réelles. Aucun rendu de données réelles ne va sur disque ou vers un juge. Le juge ne voit que des rendus headless sans données réelles.

## Une colonne d'historique montre une version par tour

Les produits d'édition par LLM montrent l'artefact à côté de la conversation. Claude ouvre l'artefact « beside your conversation » ([Claude Help Center](https://support.claude.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)). Canvas s'ouvre dans une fenêtre séparée ([OpenAI](https://openai.com/index/introducing-canvas/)). Seul un prompt de Lovable, une fuite non officielle, donne un côté : la conversation à gauche, l'aperçu à droite ([Lovable, fuite non officielle](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/Lovable/Agent%20Prompt.txt)). Les produits montrent les versions à deux endroits. Le premier est un contrôle sur chaque tour de la conversation. v0 a des contrôles de version, Lovable des cartes d'activité, Bolt des icônes. Le second est une liste d'historique : l'icône horloge de Bolt, l'onglet History de Lovable ([v0](https://v0.app/docs/versions), [Lovable](https://docs.lovable.dev/features/projects/history.md), [Bolt](https://support.bolt.new/building/using-bolt/rollback-backup)). Sliver n'a qu'une fenêtre et une barre. Je propose donc une seule colonne, qui joue les deux rôles. Je la place à droite, ce qui est un choix et non une preuve.

```
┌───────────────────────────────────────────────────────────────────┐
│ [Modifier · Pyramid viewer · v3 ▾]  add a cube on top of it     ⏎ │
├───────────────────────────────────────────┬───────────────────────┤
│                                           │ Pyramid viewer ▾  ⟲ ⟳ │
│                                           │───────────────────────│
│                                           │ v1 · Nouveau          │
│            workspace (rendu)              │  3d sphere            │
│                                           │  +4 statements        │
│                                           │ v2 · 3d cube          │
│                                           │  ~1 modifié : scene   │
│                                           │ v3 · 3d pyramid     ● │
│                                           │  ~1 modifié : scene   │
│                                           │  ↳ 1 réparation auto  │
│                                           │ [Restaurer] [Relancer]│
└───────────────────────────────────────────┴───────────────────────┘
```

Chaque carte montre un tour. Elle affiche le prompt tel que l'utilisateur l'a tapé, sur trois lignes au plus, avec un dépliage. Elle porte une puce de mode (« Nouveau » ou « Modification ») et l'étiquette de version. Un résumé de changement vient d'une comparaison des statements, sans modèle, par exemple « +2 · ~1 (`scene`) · −0 ». La carte montre aussi le statut, le tier du modèle et la durée. Une carte peut avoir une base qui n'est pas la carte précédente, par exemple après une restauration. Elle affiche alors « base : v2 ». La liste reste ainsi linéaire, sans vue en arbre. Les tours de réparation apparaissent en sous-lignes de leur carte. Une sous-ligne donne la classe du problème et le nom du statement, par exemple « HTTP 404 sur `@source orders` ». Elle ne montre jamais un corps de réponse. Un point marque la version affichée.

Les actions suivent des sens précis. **Aperçu** : un clic sur une carte affiche cette version en lecture seule. Un bandeau propose « Restaurer » ou « Revenir à v5 ». Bolt suit le même flux : aperçu, puis « Restore this version ». **Restaurer** ajoute une nouvelle version égale à la version choisie, comme v0 et Lovable, et ne supprime rien. **Relancer** sur la carte vN renvoie le même prompt avec, comme base, le parent de vN. Le résultat devient une nouvelle version en tête de liste, avec ce même parent. Les versions qui suivaient vN restent dans la liste, et leurs éditions ne sont pas rejouées. **Modifier et relancer** fait la même chose avec un texte modifié. Ces actions ne suppriment rien, donc elles n'ont pas besoin de boîte de confirmation. Ce choix évite un piège connu. Dans Lovable, « Revert and resend » revient à ce point, puis continue avec le nouveau texte ([Lovable History](https://docs.lovable.dev/features/projects/history.md)). Dans Cursor, modifier un message ancien annule le code qui suit. Un fil du forum de Cursor s'intitule d'ailleurs « Editing a previous chat message in agent mode wipes work without warning » ([Cursor forum](https://forum.cursor.com/t/editing-a-previous-chat-message-in-agent-mode-wipes-work-without-warning/137786)). Claude, lui, crée une branche de la conversation ([Claude Help Center](https://support.claude.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)). Une branche demanderait une vue en arbre. La liste linéaire avec parents suffit pour une seule fenêtre.

Le contrôle « nouveau ou modifier » reste dans la barre. Une puce à gauche du champ montre la cible : « Modifier · Pyramid viewer · v3 ». Pendant que l'utilisateur tient Cmd, elle passe à « Nouveau workspace », ce qui rend visible le sens de Cmd+Entrée. L'en-tête de la colonne liste les workspaces sauvegardés dans `~/.sliver/workspaces` et offre un bouton « Nouveau ». Les raccourcis demandent un choix. Cmd+Z appartient déjà au champ de texte de la barre. Je propose donc Cmd+[ et Cmd+] pour la version précédente et la version suivante, comme Précédent et Suivant dans un navigateur. Je propose aussi Cmd+Y pour afficher ou cacher la colonne, comme l'historique de Safari. Ces raccourcis sont des propositions, pas des faits.

Le coût est élevé, et je le chiffre en deux étapes. La fenêtre winit + wgpu ne défile pas. La colonne demande donc une zone de défilement propre : molette, découpage par scissor rect, retour à la ligne du texte, zones de clic et survol. L'étape A coûte peu. Elle ajoute la puce « v3/5 » dans la barre, les raccourcis Cmd+[ et Cmd+] et un message bref « Restauré : v2 ». Cette étape donne l'annulation sans aucune colonne. L'étape B ajoute la colonne complète. Les vignettes PNG des versions restent hors du premier jet. Une vignette rendue avec des données réelles ne doit pas aller sur disque.

## Six points restent sans preuve directe

Premier point : aucune étude ne mesure des versions périmées dans une session d'édition d'artefact. Les preuves viennent de tâches clé-valeur et de QA (PI-LLM, Qiao, Yang, Kurfalı), plus une observation dans sliver. Le sens du biais dépend aussi du modèle. Kurfalı et Östling ne trouvent pas d'effet de récence général, et la répétition pèse plus que la position ([Kurfalı & Östling](https://aclanthology.org/anthology-files/pdf/emnlp/2025.emnlp-main.1742.pdf)). PI-LLM inclut DeepSeek-V3, mais aucune étude ne teste la V4.1. Le repli reste la bonne correction, quel que soit le sens du biais. Il retire le choix au modèle.

Deuxième point : le journal des intentions est une synthèse non testée. Il peut aider pour « comme avant ». Il peut aussi nuire, car il répète des intentions remplacées. Seul l'A/B tranchera.

Troisième point : aucune étude ne mesure le patch par nom. Les chiffres DeepSeek sur les formats d'édition portent sur la V3.2. Dans une réplication de 2026, l'écart entre modèles dépassait l'écart entre formats ([nwyin](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2)). Le choix doit donc se mesurer sur le modèle de production.

Quatrième point : la documentation DeepSeek ne dit pas ce que font les anciens noms après le 2026-07-24. Elle ne dit pas non plus si l'unité minimale de 64 tokens de 2024 vaut encore ([DeepSeek, 2024-08-02](https://api-docs.deepseek.com/news/news0802)).

Cinquième point : trois faits du DSL ne sont pas connus. Ce sont les références avant définition, le sort des directives sans nom et l'effet des statements orphelins. Le test d'équivalence de la recommandation 1 les tranche.

Sixième point : les gains de la réécriture Mediator viennent de tâches où la spécification arrive par morceaux, pas de courtes éditions. Les juges VLM restent faibles sur les petits changements spatiaux. Les simulateurs d'utilisateurs ont des biais propres. Des tours écrits à la main, puis figés, restent la base de la suite. Le côté de la colonne et le sens de « Relancer » sont des choix de produit, pas des résultats.

## Conclusion

Le bug du 2026-12-11 ne demande pas une meilleure consigne. Il demande un autre contexte. La sémantique « le dernier statement gagne » du DSL est à la fois la cause et le remède. Elle a rendu le `transcript` append-only inoffensif pour le runtime, mais trompeur pour le modèle. La même sémantique rend le repli trivial et le patch par nom naturel. Le modèle n'a plus à deviner quelle version est vivante, car l'application le sait déjà.

La pile de versions sert trois usages à la fois. Elle porte l'annulation de l'utilisateur. Elle fournit la lignée du journal des intentions. Elle donne à l'évaluation sa vérité de référence, car une annulation doit retrouver la version visée octet pour octet. L'ordre de travail découle de ce constat. D'abord le repli et la chaîne de régression, qui coûtent peu et corrigent l'échec observé. Ensuite les noms DeepSeek et la pile de versions. Le journal, le format patch et la colonne d'historique viennent en dernier, chacun validé par la suite multi-tours plutôt que par la littérature.
