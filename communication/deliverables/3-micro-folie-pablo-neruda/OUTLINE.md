# Micro-Folie Pablo Neruda - structure du dossier

Plan de la structure du dossier de présentation à envoyer à la Micro-Folie Pablo Neruda (Champs-sur-Marne). Format convenu avec le lieu : 3 mini-stages de vidéomapping d'une demi-journée en semaine, groupes différents à chaque séance et même déroulé, puis restitution le weekend en projection mapping sur la façade du bâtiment.

Ce fichier n'est **pas** le dossier : c'est son squelette. Chaque section indique son objectif, les points à couvrir, et les `TODO` à remplir. Une fois la structure validée, on la passe en HTML stylé + PDF (en clonant `1-communale-2026-application/`, qui contient le template et le script d'export).

**Une règle pour tout le dossier** : chaque section doit répondre à une question que se pose le responsable du lieu. Si une section ne fait que nous faire plaisir, elle se coupe.

## 1. Couverture / pitch

**Objectif** : en 5 secondes, qu'on comprenne le projet et qu'on ait envie de lire la suite.

- Titre du projet. `TODO` : à trouver - pas encore de nom.
- Lede en une ou deux phrases : apprendre à des jeunes du quartier à créer du vidéomapping, et projeter leur travail sur la façade de leur propre Micro-Folie.
- Trois cartes résumé : **Ateliers** / **Création** / **Restitution**. (Reprend le pattern à 3 volets du dossier Communale, qui fonctionne bien visuellement.)
- Image d'accroche. `TODO(Anaïs)` : choisir une image de mapping ou de VJing qui donne envie, en pleine largeur.

## 2. Qui nous sommes

**Objectif** : montrer que ce sont deux personnes qui font ça pour de vrai, pas un projet d'école.

- **Anaïs Sarata Gougne** (Talia'Kah) - VJ. Une ligne + lien portfolio. `TODO(Anaïs)` : ta ligne de présentation, ta sélection d'images de projets, et mentionne ton expérience d'encadrement / médiation si tu en as (c'est ce qui les rassurera le plus sur les ateliers).
- **Jules Fouchy** - développeur de Coollab, VJ. Une ligne + lien portfolio (<https://julesfouchy.github.io/i-did-that>).
- Deux ou trois images de nos travaux respectifs. `TODO(Anaïs)` : tes images.

## 3. Pourquoi ce projet, ici

**Objectif** : que le lieu comprenne que le projet est fait *pour lui*, pas recyclé d'ailleurs.

- Le bâtiment comme sujet : les participants projettent sur le lieu qu'ils fréquentent déjà. C'est l'angle central du projet, à ne pas diluer.
- Lien avec la mission de médiation numérique des Micro-Folies : découvrir un outil de création, pas juste regarder une projection.
- **Coollab est libre et gratuit** : les participants peuvent le réinstaller chez eux et continuer après le stage. C'est l'argument le plus fort du dossier - il mérite sa propre phrase, pas une puce noyée dans une liste.

## 4. Quel public

**Objectif** : répondre à « est-ce que c'est pour notre public ? » sans les obliger à deviner.

- Enfants / ados. `TODO` : proposer une tranche d'âge concrète (à valider avec le lieu - mieux vaut proposer et se faire corriger que rester vague).
- Parents bienvenus sur la même séance, en participant et pas en spectateur.
- **Aucun prérequis technique** - ni informatique, ni artistique. À dire explicitement.
- Taille de groupe cible, et pourquoi ce chiffre (on encadre à deux, ce qui permet un vrai suivi individuel). `TODO` : fixer le nombre.

## 5. Déroulé d'une séance

**Objectif** : qu'ils voient concrètement à quoi ressemble une demi-journée.

- **À énoncer en ouverture de section** : les 3 demi-journées accueillent des groupes différents et suivent le même déroulé. Chaque séance est autonome et complète - ce n'est pas une progression en 3 épisodes. Sans cette phrase, le lecteur suppose spontanément le contraire.
- L'arc d'une demi-journée : découverte et manipulation → création de son propre visuel → chacun repart avec un rendu qui sera projeté sur la façade.
- Dire ce que le participant **produit concrètement** - c'est la question que se pose un médiateur. `TODO` : décider avec Anaïs ce qu'on vise comme production réaliste en une demi-journée, et l'écrire noir sur blanc.
- Préciser que les rendus sont conservés jusqu'à la restitution.

## 6. La restitution

**Objectif** : donner à voir l'événement, et leur permettre de se projeter dans leur propre programmation.

- Soirée weekend, projection mapping sur la façade.
- C'est le seul moment où les trois groupes se rejoignent : la projection agrège les productions des 3 séances, en alternance avec la partie qu'on réalise nous-mêmes pour tenir la durée et donner une cohérence à l'ensemble.
- Format : passage libre ou horaire annoncé, durée indicative. `TODO` : trancher, ou proposer les deux et laisser le lieu choisir selon ses habitudes.
- Dire que les participants et leurs familles sont évidemment invités - c'est souvent ce qui motive l'inscription.

## 7. Comment ça marche techniquement

**Objectif** : montrer qu'il y a un vrai savoir-faire derrière, sans assommer.

**Court : 2 ou 3 paragraphes maximum, et pas de fiches techniques.** La preuve qu'on est sérieux n'est pas une liste de références de vidéoprojecteurs - c'est qu'on développe notre propre logiciel et qu'on a déjà fait tourner cette chaîne en conditions réelles.

- **Coollab** - logiciel open source de création visuelle générative en temps réel, développé par Jules. Node-based, shaders, particules, réaction à l'audio, contrôle MIDI. <https://coollab-art.com/>
- **Le mapping** - comment on découpe et on cale l'image sur la géométrie réelle du bâtiment, plutôt que de projeter un rectangle.
- **La chaîne** - de l'ordinateur au vidéoprojecteur, en une phrase ou deux.
- Un encadré « **déjà éprouvé** » avec deux références concrètes : le mapping 4 murs en 14573×760 au Club de la Communale (Saint-Ouen), et le workshop Coollab donné par Jules au Peckham Digital Festival (Londres). Ces deux-là suffisent - elles couvrent l'axe technique et l'axe pédagogique.

## 8. Ce dont on a besoin

**Objectif** : qu'ils puissent évaluer la faisabilité chez eux sans nous rappeler.

Deux listes séparées, et le split est important - il montre qu'on arrive équipés.

**Espace**

- Une salle pour les ateliers : tables, prises électriques, obscurcissement au moins partiel, une surface pour projeter les essais.
- Pour la restitution : un point de vue dégagé sur la façade pour installer le vidéoprojecteur, et un accès électrique extérieur.

**Matériel**

- *Ce qu'on apporte* : ordinateurs, contrôleurs MIDI, Coollab.
- *Ce qu'on demande au lieu* : le vidéoprojecteur de la restitution (puissance à discuter selon la taille de la façade et l'éclairage public alentour), un vidéoprojecteur ou écran pour les ateliers, et la sono si la restitution est sonorisée.

## 9. Calendrier

**Objectif** : montrer qu'on s'adapte, tout en cadrant le format.

- Pas de dates arrêtées : le format est 3 demi-journées en semaine + restitution le weekend, et on se cale sur leur programmation.
- Mentionner qu'on a besoin d'une **visite de repérage de la façade en amont** - c'est une contrainte réelle, autant la poser tôt.

## 10. Contact

<coollab.lib@gmail.com>

## À clarifier avec le lieu

À poser dans le mail d'accompagnement, ou en fin de dossier si on veut leur donner la main.

- Tranche d'âge visée.
- Taille des groupes.
- Qui fournit le vidéoprojecteur de la restitution.
- Quelle façade exactement, et sa géométrie (une visite de repérage tranchera).
- Restitution sonorisée ou non - et si oui, avec quelle programmation musicale.
- Comment ils recrutent les participants : leurs ateliers existants, le périscolaire, un autre canal ?

## Pas dans le dossier

- **Budget / rémunération** - se discute séparément avec le lieu, hors dossier.
