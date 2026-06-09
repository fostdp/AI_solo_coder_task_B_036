class AdvancedFeaturesUtils {
    static formatFatigueLevel(level) {
        const levels = {
            'normal': { text: '正常', color: '#00ff88' },
            'attention': { text: '注意', color: '#ffcc00' },
            'warning': { text: '警告', color: '#ff8800' },
            'critical': { text: '临界', color: '#ff3366' }
        };
        return levels[level] || { text: level, color: '#888888' };
    }

    static formatDamageSeverity(severity) {
        const severities = {
            'none': { text: '无损伤', color: '#00ff88' },
            'mild': { text: '轻微', color: '#ffcc00' },
            'moderate': { text: '中度', color: '#ff8800' },
            'severe': { text: '严重', color: '#ff3366' },
            'critical': { text: '临界', color: '#ff0000' }
        };
        return severities[severity] || { text: severity, color: '#888888' };
    }

    static formatMaintenancePriority(priority) {
        const priorities = {
            'emergency': { text: '紧急', color: '#ff0000' },
            'high': { text: '高', color: '#ff3366' },
            'medium': { text: '中', color: '#ff8800' },
            'low': { text: '低', color: '#00ff88' }
        };
        return priorities[priority] || { text: priority, color: '#888888' };
    }

    static formatTimestamp(isoString) {
        if (!isoString) return '--';
        const date = new Date(isoString);
        return date.toLocaleString('zh-CN', {
            year: 'numeric',
            month: '2-digit',
            day: '2-digit',
            hour: '2-digit',
            minute: '2-digit'
        });
    }

    static formatHoursToYears(hours) {
        const years = hours / (365 * 24);
        return years.toFixed(1);
    }

    static calculateRemainingLifePercentage(currentDamage, threshold = 0.8) {
        if (currentDamage >= threshold) return 0;
        return Math.max(0, ((threshold - currentDamage) / threshold) * 100);
    }

    static getWindSpeedDescription(speed) {
        if (speed < 3) return '微风';
        if (speed < 10) return '轻风';
        if (speed < 20) return '中风';
        if (speed < 30) return '强风';
        return '狂风';
    }

    static getWaveHeightDescription(height) {
        if (height < 0.5) return '平静';
        if (height < 1.5) return '轻浪';
        if (height < 3) return '中浪';
        if (height < 5) return '大浪';
        return '巨浪';
    }

    static isSailWindowValid(window) {
        if (!window) return false;
        return window.wind_speed < 15 && 
               window.wave_height < 2 && 
               window.visibility > 5;
    }

    static generateGaugeSVG(value, maxValue, threshold, label, unit) {
        const percentage = Math.min(value / maxValue, 1);
        const angle = percentage * 180;
        const color = value >= threshold ? '#ff3366' : 
                      value >= threshold * 0.7 ? '#ff8800' : '#00ff88';
        
        return `
            <svg viewBox="0 0 200 120" class="gauge-svg">
                <path d="M20 100 A80 80 0 0 1 180 100" 
                      fill="none" stroke="#333" stroke-width="12" stroke-linecap="round"/>
                <path d="M20 100 A80 80 0 0 1 ${20 + 160 * percentage} 100" 
                      fill="none" stroke="${color}" stroke-width="12" stroke-linecap="round"/>
                <text x="100" y="85" text-anchor="middle" class="gauge-value">${value.toFixed(2)}</text>
                <text x="100" y="105" text-anchor="middle" class="gauge-label">${label}</text>
                <text x="100" y="118" text-anchor="middle" class="gauge-unit">${unit}</text>
            </svg>
        `;
    }

    static generateHealthRingSVG(score) {
        const color = score >= 80 ? '#00ff88' : 
                      score >= 60 ? '#ffcc00' : 
                      score >= 40 ? '#ff8800' : '#ff3366';
        const circumference = 2 * Math.PI * 45;
        const offset = circumference - (score / 100) * circumference;
        
        return `
            <svg viewBox="0 0 120 120" class="health-ring">
                <circle cx="60" cy="60" r="45" fill="none" stroke="#333" stroke-width="8"/>
                <circle cx="60" cy="60" r="45" fill="none" stroke="${color}" stroke-width="8"
                        stroke-dasharray="${circumference}" stroke-dashoffset="${offset}"
                        transform="rotate(-90 60 60)" stroke-linecap="round"/>
                <text x="60" y="65" text-anchor="middle" class="health-score">${score}</text>
            </svg>
        `;
    }

    static debounce(func, wait) {
        let timeout;
        return function executedFunction(...args) {
            const later = () => {
                clearTimeout(timeout);
                func(...args);
            };
            clearTimeout(timeout);
            timeout = setTimeout(later, wait);
        };
    }

    static throttle(func, limit) {
        let inThrottle;
        return function(...args) {
            if (!inThrottle) {
                func.apply(this, args);
                inThrottle = true;
                setTimeout(() => inThrottle = false, limit);
            }
        };
    }
}

window.AdvancedFeaturesUtils = AdvancedFeaturesUtils;
